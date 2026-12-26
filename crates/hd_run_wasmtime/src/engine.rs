use std::sync::Arc;

use hd_base::HashSet;
use hd_cache::CacheStore;
use hd_run::{HostSetup, Instance, LoadError, StartError};
use wasmtime::{Linker, Store};

use super::instance::WasmtimeInstance;
use crate::host::{
    Host, HostIo, Stop, define, package, start_clock, supported, unsupported_message,
};
use crate::runtime::epochs;
use crate::{cache, limits};

/// The wasmtime configuration of §18.1, as data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineConfig {
    pub cranelift_opt: OptLevel,
    /// Compiler workers for one module; fixture pools leave this at one.
    pub compilation_jobs: usize,
    /// `Config::max_wasm_stack`: the profile's stack limit.
    pub max_wasm_stack: usize,
    /// Whether compiled code checks the engine's epoch at each function
    /// entry and loop back edge (`Config::epoch_interruption`), which is
    /// how the host stops Wasm that computes and never calls it: a wall
    /// deadline (`--time-limit`, a test's time limit), guest sampling
    /// (`--profile`), a REPL stop, an embedder's [`crate::HostInterrupt`].
    /// A plain `hd run` needs none: an unhandled Ctrl-C ends the process
    /// (`cli.cancel.kill`). A module compiled either way loads only into
    /// an engine of the same choice: it is part of the engine's key and of
    /// wasmtime's compatibility hash, which keys every image.
    pub epochs: bool,
    /// What native symbols the program's code is registered with. A stage
    /// of the compiler registers none ([`crate::Stage`]): `HD_PROFILE` asks
    /// about the program, and a host may have no such profiler.
    pub profiler: Option<hd_run::NativeProfiler>,
    /// Whether compiled code counts the instructions it runs
    /// (`Config::consume_fuel`), so that a stage's work can be reported
    /// (`HD_WORK`'s `stage_fuel`). It is part of the same hash.
    pub metered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OptLevel {
    /// The dev pipeline: no optimization, backtracking register allocator
    /// (§18.1).
    None,
    /// The optimized pipeline, `--release`.
    Speed,
}

impl EngineConfig {
    /// The engine options of a build's optimization level
    /// (`crates/hd_opt/DESIGN.md` (optimization pipelines) §3.1): Cranelift `None` for the dev pipeline
    /// (`hd run`), `Speed` for the optimized one (`--release`).
    #[must_use]
    pub fn pipeline(level: hd_base::OptLevel) -> EngineConfig {
        EngineConfig {
            cranelift_opt: match level {
                hd_base::OptLevel::Dev => OptLevel::None,
                hd_base::OptLevel::Optimized => OptLevel::Speed,
            },
            compilation_jobs: 1,
            // 16 MiB (#2396): reserved address space, touched only as
            // frames grow, so deep recursion costs nothing until it runs.
            max_wasm_stack: 16 << 20,
            epochs: true,
            profiler: hd_run::NativeProfiler::from_env(),
            metered: false,
        }
    }
}

impl EngineConfig {
    /// The engine options of a program run at `level`: epoch checks only
    /// when what stops Wasm that computes from outside is in use, its time
    /// limit (`wall_ms`) or guest sampling. A Ctrl-C needs none
    /// (`cli.cancel.kill`).
    #[must_use]
    pub fn run(level: hd_base::OptLevel, wall_ms: Option<u64>, sampling: bool) -> EngineConfig {
        EngineConfig {
            epochs: wall_ms.is_some() || sampling,
            ..EngineConfig::pipeline(level)
        }
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig::pipeline(hd_base::OptLevel::Dev)
    }
}

/// The room for the compiler's own work on a stage's stack: what a thread
/// that compiles has.
const ANSWER_STACK: usize = 32 << 20;

/// The native stack of the thread a program runs on: its Wasm stack limit
/// and room for the host and the compiler. A caller runs `run` (or the
/// `Engine` methods) on a thread with at least this much stack.
#[must_use]
pub fn thread_stack(config: &EngineConfig) -> usize {
    config.max_wasm_stack + (8 << 20)
}

pub struct WasmtimeEngine {
    pub config: EngineConfig,
    pub(crate) engine: Arc<wasmtime::Engine>,
    pub(crate) profile: crate::profiles::RuntimeProfile,
}

impl WasmtimeEngine {
    /// The engine of `config`, or the reason wasmtime refused it.
    pub fn new(config: EngineConfig) -> Result<WasmtimeEngine, String> {
        Self::new_with_profile(config, crate::profiles::RuntimeProfile::Default)
    }

    /// Creates an engine with explicitly scoped conformance fixture providers.
    /// Ordinary engines never accept the fixture-only imports.
    pub fn new_with_profile(
        config: EngineConfig,
        profile: crate::profiles::RuntimeProfile,
    ) -> Result<WasmtimeEngine, String> {
        start_clock();
        let shared = cache::ondemand(&config)?;
        Ok(WasmtimeEngine {
            config,
            engine: Arc::clone(&shared.engine),
            profile,
        })
    }

    pub(crate) fn package(&self, wasm: &[u8]) -> Result<Option<Arc<package::Package>>, LoadError> {
        // The package imports the contract describes are resolved at
        // instantiation, against the embedder's registry, if any.
        let metadata = hd_host_abi::schema::module_metadata(wasm)
            .map_err(|why| LoadError::Engine(format!("invalid package host contract: {why}")))?;
        let c_tables = metadata.c_tables;
        let package = metadata
            .contract
            .map(|contract| Arc::new(package::Package::new(contract, c_tables)));
        let imports = hd_run::module_imports(wasm).map_err(LoadError::NotHd)?;
        if let Some((m, n)) = imports.iter().find(|(m, n)| {
            !supported(m, n, self.profile) && !package.as_ref().is_some_and(|p| p.describes(m, n))
        }) {
            return Err(LoadError::Engine(unsupported_message(m, n)));
        }
        Ok(package)
    }

    /// Instantiates `m` with its standard streams on `io`.
    pub fn instantiate_with(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
    ) -> Result<WasmtimeInstance, StartError> {
        self.instantiate_host(m, host_of(setup, io))
    }

    /// [`WasmtimeEngine::instantiate_with`] with an embedder's native
    /// package providers (`cli.host.package.native-registration`): the one
    /// registry its generated companion built, passed by value.
    ///
    /// Preflight (`host/package.rs`) resolves every root trait of the
    /// module's contract to the registration of its nominal identity before
    /// anything is linked or the guest starts, and refuses a missing,
    /// mismatched, duplicate or unrequired registration naming the trait
    /// (`native-provider-missing`, `native-mismatch`, `duplicate`). A
    /// registered trait runs only when `setup.grants.consent`, the app
    /// manifest's consent, grants it (`native-two-keys`): `hd` fills it from
    /// `hd.toml`, and an embedder from its own manifest with
    /// [`hd_run::Grants::resolve`] or [`hd_run::Consent::new`].
    pub fn instantiate_with_bindings(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        bindings: crate::native::Bindings,
    ) -> Result<WasmtimeInstance, StartError> {
        self.instantiate_native(m, host_of(setup, io), Some(bindings), Entry::Main)
    }

    /// [`WasmtimeEngine::instantiate_with`], with the run's cancellation,
    /// sampling, native libraries and initial durable-replay phase.
    pub(crate) fn instantiate_run(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        options: &crate::RunOptions<'_>,
        sampling: Option<crate::sampling::Collector>,
    ) -> Result<WasmtimeInstance, StartError> {
        let mut host = host_of(setup, io);
        if options.engine.is_some_and(|engine| {
            engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .replaying()
        }) {
            // Instantiation can execute epoch-instrumented Wasm. Leave the
            // wall deadline unarmed before that first instruction; only
            // end_replay starts its clock (cli.resume.time-limit.live).
            host.begin_replay();
        }
        host.sampling = sampling;
        host.c_libraries = Arc::from(options.c);
        if let Some((interrupt, _)) = options.cancel {
            host.interrupt = Some(Arc::clone(&interrupt.flag));
        }
        let bindings = options.bindings.map(|make| make());
        let mut inst = self.instantiate_native(m, host, bindings, Entry::Main)?;
        if let Some((interrupt, bound)) = options.cancel {
            *interrupt
                .waker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(inst.store.data().reactor.waker());
            if interrupt.flag.load(std::sync::atomic::Ordering::Relaxed) {
                interrupt.request();
            }
            inst.host_cancel = Some(crate::cancel::HostCancel::new(bound));
        }
        Ok(inst)
    }

    /// Instantiates `m` with no native package provider: a module whose
    /// contract requires a root trait is refused before the guest starts
    /// (`cli.host.package.native-cli-binds-c`).
    pub(crate) fn instantiate_host(
        &self,
        m: &Module,
        host: Host,
    ) -> Result<WasmtimeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Main)
    }

    /// A worker instance of `m` (`std-remote.workers.serve`): `hd.init`,
    /// then `hd.worker`.
    pub(crate) fn instantiate_worker(
        &self,
        m: &Module,
        host: Host,
    ) -> Result<WasmtimeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Worker)
    }

    /// A step instance of `m` (`std-remote.steps.export`): `hd.init`, then
    /// `hd.step`.
    pub(crate) fn instantiate_step(
        &self,
        m: &Module,
        host: Host,
    ) -> Result<WasmtimeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Step)
    }

    fn instantiate_native(
        &self,
        m: &Module,
        mut host: Host,
        bindings: Option<crate::native::Bindings>,
        entry: Entry,
    ) -> Result<WasmtimeInstance, StartError> {
        let poll = match entry {
            Entry::Main => "hd.poll",
            Entry::Worker => "hd.worker",
            Entry::Step => "hd.step",
        };
        // A send starts a worker on this module (`std-remote.workers.host`).
        host.workers.spawn = Some(crate::workers::Spawn {
            config: self.config,
            engine: Arc::clone(&self.engine),
            profile: self.profile,
            module: Arc::clone(&m.0),
            package: m.2.clone(),
            test: None,
        });
        let package = m.2.as_deref();
        let mut linker = Linker::new(&self.engine);
        let mut defined = HashSet::default();
        if entry == Entry::Worker {
            // A worker binds no provider: its imports link and trap
            // (`package::define_absent`).
            package::define_absent(&mut linker, &m.0, package, &mut defined)
                .map_err(StartError::Engine)?;
        } else {
            host.natives = package::preflight(package, bindings, &host.grants.consent)?;
            let c = package::c_preflight(package, &host.c_libraries, &host.grants.consent)?;
            host.c_providers = c.providers;
            host.c_handles = c.handles;
        }
        let mut store = new_store(&self.engine, host, self.config.epochs)?;
        if entry != Entry::Worker {
            package::define(
                &mut linker,
                &m.0,
                package,
                &mut defined,
                crate::host::boundary::Parks::Never,
            )?;
        }
        define(&mut linker, &m.0, self.profile, &mut defined).map_err(StartError::Engine)?;
        link_heap(&mut linker, &mut store, &m.0).map_err(StartError::Engine)?;
        let instance = match linker.instantiate(&mut store, &m.0) {
            Ok(instance) => instance,
            Err(error)
                if limits::is_heap_exhausted(&error)
                    || matches!(error.downcast_ref::<Stop>(), Some(Stop::TimeLimit)) =>
            {
                let mut stopped = WasmtimeInstance::stopped(store, Arc::clone(&self.engine));
                stopped.trapped(&error);
                return Ok(stopped);
            }
            Err(error) => return Err(StartError::Engine(error.to_string())),
        };
        // A C call's pointer arguments, and the references a native call
        // lends its provider (`module.host.package.native-references`),
        // address the guest heap, which a module exports when it has
        // either.
        store.data_mut().c_heap = instance.get_export(&mut store, "hd.heap");
        let mut run = WasmtimeInstance::from_instance(
            store,
            Arc::clone(&self.engine),
            instance,
            "hd.init",
            poll,
        )?;
        // A durable resume calls imports to send calls again
        // (`resume_durable`); keeping the definitions costs no lookup.
        run.linker = Some(linker);
        run.report.clone_from(&m.1);
        Ok(run)
    }
}

/// The host state of one instance of `setup`, its standard streams on `io`.
fn host_of(setup: &HostSetup, io: HostIo) -> Host {
    Host::new(
        io,
        setup.args.clone(),
        setup.program.clone(),
        setup.grants.clone(),
        setup.limits.wall_ms,
    )
}

/// The address space each linear memory reserves. A heap that threads share
/// never moves, so it can't grow past its reservation, and neither can a
/// memory of the test pool: this is what such a Wasm64 heap declares
/// (`hd_wasm::module::shared_heap_pages`), 16 GiB. Any other heap moves once
/// it outgrows this. A Wasm32 heap needs 4 GiB of it for its loads to go
/// without bounds checks.
///
/// cost: address space alone, until a page is touched.
pub const MEMORY_RESERVATION: u64 = 16 << 30;

/// Wasmtime settings, plus the native symbol registration `config` selects.
#[must_use]
pub fn wasmtime_config(config: EngineConfig) -> wasmtime::Config {
    let mut c = wasmtime::Config::new();
    c.wasm_gc(false)
        .wasm_multi_value(true)
        .wasm_bulk_memory(true)
        // The atomics of `std.rt.memory`, and the shared heap of a program
        // that starts threads (`module.rt.thread.heap`, a tier 2 feature).
        .wasm_threads(true)
        .shared_memory(true)
        .wasm_extended_const(true)
        // A Wasm64 program's heap is a 64-bit memory (`types.usize.targets`,
        // `module.rt.memory.pages.wasm64`); the exchange buffer stays 32-bit.
        .wasm_memory64(true)
        .memory_reservation(MEMORY_RESERVATION)
        // Release builds lower marked calls to `return_call` (#2422).
        // Wasmtime's Cranelift code uses its `tail` convention whether or
        // not the proposal is on, so this changes no machine code.
        .wasm_tail_call(true)
        .epoch_interruption(config.epochs)
        .consume_fuel(config.metered)
        // Guest faults use signal handlers on macOS too, as on Linux. The
        // Mach-port handler thread aborts the process when any handled
        // signal (tokio's SIGCHLD for `Process.run!`, Ctrl-C) lands on it
        // (#160, `tests/child_signals.rs`). The trap handler is
        // process-wide: every engine in the process must agree.
        .macos_use_mach_ports(false)
        // A panic report lists every frame (cli.test.report.frame), not
        // wasmtime's default twenty. A frame takes at least 16 bytes of the
        // Wasm stack (a return address and a frame pointer), so this bound
        // drops none. A backtrace is taken only on a trap, into a vector of
        // this capacity.
        .wasm_backtrace_max_frames(std::num::NonZeroUsize::new(
            (config.max_wasm_stack / 16).max(1),
        ))
        .max_wasm_stack(config.max_wasm_stack)
        // A stage runs on a stack of its own (`stage.rs`), and what the
        // compiler answers it runs there too, above the stage's frames.
        // cost: address space alone, until a page is touched.
        .async_stack_size(config.max_wasm_stack + ANSWER_STACK)
        // Single-program callers opt in within their job budget; fixture
        // pools already parallelize across modules and stay serial here.
        .parallel_compilation(config.compilation_jobs > 1)
        .cranelift_opt_level(match config.cranelift_opt {
            OptLevel::None => wasmtime::OptLevel::None,
            OptLevel::Speed => wasmtime::OptLevel::Speed,
        });
    if let Some(profiler) = config.profiler {
        c.profiler(match profiler {
            hd_run::NativeProfiler::PerfMap => wasmtime::ProfilingStrategy::PerfMap,
            hd_run::NativeProfiler::JitDump => wasmtime::ProfilingStrategy::JitDump,
        });
    }
    c
}

/// Links the shared heap of a program that starts threads
/// (`module.rt.thread.heap`): the store's own, a thread's, or a new one of
/// the module's import type, which the store keeps for the threads it
/// starts. Nothing for a module that imports no heap.
pub(crate) fn link_heap(
    linker: &mut Linker<Host>,
    store: &mut Store<Host>,
    module: &wasmtime::Module,
) -> Result<(), String> {
    let Some(ty) = module.imports().find_map(|i| {
        (i.module() == "hd:rt" && i.name() == "heap")
            .then(|| i.ty().memory().cloned())
            .flatten()
    }) else {
        return Ok(());
    };
    let heap = match store.data().workers.heap.clone() {
        Some(heap) => heap,
        None => wasmtime::SharedMemory::new(store.engine(), ty).map_err(|e| format!("{e:#}"))?,
    };
    store.data_mut().workers.heap = Some(heap.clone());
    linker
        .define(&mut *store, "hd:rt", "heap", heap)
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// The message of a run that needs epoch checks on code compiled without
/// them: a plain release image's.
pub(crate) const NO_EPOCHS: &str = "this native image was built without the checks that `--time-limit` and `--profile` need; run it with `hd run --release` from its package, which builds one with them, or from a `--format wasm` build";

/// A store of `host` on `engine`, whose code has epoch checks when
/// `epochs` ([`EngineConfig::epochs`]); refused when the host needs them
/// (sampling, a deadline, an interrupt) and the code has none.
pub(crate) fn new_store(
    engine: &Arc<wasmtime::Engine>,
    host: Host,
    epochs: bool,
) -> Result<Store<Host>, StartError> {
    if !epochs && (host.sampling.is_some() || host.has_wall_limit() || host.interrupt.is_some()) {
        return Err(StartError::Refused(NO_EPOCHS.into()));
    }
    // A typed allocation failure of the store's metadata is a startup
    // error, not a guest heap-exhausted panic or a Rust panic.
    let mut store = Store::try_new(engine, host).map_err(|error| {
        StartError::Engine(format!("cannot create the wasmtime store: {error:#}"))
    })?;
    if !epochs {
        // Nothing outside stops Wasm that computes: no deadline, sampling
        // or interrupt is set (above).
        return Ok(store);
    }
    if let Some(samples) = store.data().sampling.clone() {
        crate::sampling::attach(engine, &mut store, samples).map_err(StartError::Engine)?;
    } else if store.data().has_wall_limit() || store.data().interrupt.is_some() {
        epochs::register(engine).map_err(StartError::Engine)?;
        store.epoch_deadline_callback(|cx| {
            cx.data().check_deadline()?;
            Ok(wasmtime::UpdateDeadline::Continue(1))
        });
        store.set_epoch_deadline(1);
    } else {
        store.epoch_deadline_trap();
        store.set_epoch_deadline(u64::MAX / 2);
    }
    Ok(store)
}

/// Which export an instance polls, and whether it binds the package's
/// providers: a worker does not (`std-remote.workers.host`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Main,
    Worker,
    Step,
}

/// A compiled module. The artifact is shared: loading identical bytes
/// returns the same compilation (see `cache`). Its package host contract,
/// when it has one, is decoded and indexed once here.
pub struct Module(
    pub(crate) Arc<wasmtime::Module>,
    pub(crate) Option<crate::checked_report::Report>,
    pub(crate) Option<Arc<package::Package>>,
);

impl WasmtimeEngine {
    pub fn load(&self, wasm: &[u8], _cache: &dyn CacheStore) -> Result<Module, LoadError> {
        if wasm.get(..4) != Some(b"\0asm") {
            return Err(LoadError::NotHd("not a Wasm module".into()));
        }
        let package = self.package(wasm)?;
        let shared = cache::ondemand(&self.config).map_err(LoadError::Engine)?;
        shared
            .cache
            .get_or_compile(&shared.engine, wasm)
            .map(|module| Module(module, crate::checked_report::Report::read(wasm), package))
            .map_err(|e| LoadError::Engine(format!("{e:#}")))
    }
    pub fn instantiate(
        &self,
        m: &Module,
        host: &HostSetup,
    ) -> Result<Box<dyn Instance>, StartError> {
        Ok(Box::new(self.instantiate_with(
            m,
            host,
            HostIo::process(),
        )?))
    }
}

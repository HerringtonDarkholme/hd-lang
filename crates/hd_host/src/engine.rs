use std::sync::Arc;

use hd_base::HashSet;
use hd_engine::{Linker, Store};
use hd_run::{HostSetup, Instance, LoadError, StartError};

use super::instance::NativeInstance;
use crate::host::{
    Host, HostIo, Stop, define, package, start_clock, supported, unsupported_message,
};
use crate::runtime::epochs;
use crate::{cache, limits};

/// The engine's options, as data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EngineConfig {
    /// The threads that compile one module; fixture pools, which compile
    /// modules side by side, leave this at one.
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
    /// an engine of the same choice, which is in every image's key.
    pub epochs: bool,
    /// What native symbols the program's code is registered with. A stage
    /// of the compiler registers none ([`crate::Stage`]): `HD_PROFILE` asks
    /// about the program, and a host may have no such profiler.
    pub profiler: Option<hd_run::NativeProfiler>,
    /// Whether compiled code counts the instructions it runs
    /// (`Config::consume_fuel`), so that a stage's work can be reported
    /// (`HD_WORK`'s `stage_fuel`). It is in the same key.
    pub metered: bool,
    /// Whether the modules are what hd's own link wrote for this engine
    /// (`Config::linked`): then a function may be in hd's low-level IR. A Wasm
    /// file has no such function, and one that has is refused.
    pub linked: bool,
}

impl EngineConfig {
    /// The engine options of a program's run: epoch checks only when what
    /// stops Wasm that computes from outside is in use, its time limit
    /// (`wall_ms`) or guest sampling. A Ctrl-C needs none
    /// (`cli.cancel.kill`).
    #[must_use]
    pub fn run(wall_ms: Option<u64>, sampling: bool) -> EngineConfig {
        EngineConfig {
            epochs: wall_ms.is_some() || sampling,
            ..EngineConfig::default()
        }
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            compilation_jobs: 1,
            // 16 MiB (#2396): reserved address space, touched only as
            // frames grow, so deep recursion costs nothing until it runs.
            max_wasm_stack: 16 << 20,
            epochs: true,
            profiler: hd_run::NativeProfiler::from_env(),
            metered: false,
            linked: false,
        }
    }
}

/// The native stack of the thread a program runs on: its Wasm stack limit
/// and room for the host and the compiler. A caller runs `run` (or the
/// `Engine` methods) on a thread with at least this much stack.
#[must_use]
pub fn thread_stack(config: &EngineConfig) -> usize {
    config.max_wasm_stack + (8 << 20)
}

pub struct NativeEngine {
    pub config: EngineConfig,
    pub(crate) engine: Arc<hd_engine::Engine>,
    pub(crate) profile: crate::profiles::RuntimeProfile,
}

impl NativeEngine {
    /// The engine of `config`, or the reason the engine refused it.
    pub fn new(config: EngineConfig) -> Result<NativeEngine, String> {
        Self::new_with_profile(config, crate::profiles::RuntimeProfile::Default)
    }

    /// Creates an engine with explicitly scoped conformance fixture providers.
    /// Ordinary engines never accept the fixture-only imports.
    pub fn new_with_profile(
        config: EngineConfig,
        profile: crate::profiles::RuntimeProfile,
    ) -> Result<NativeEngine, String> {
        start_clock();
        let shared = cache::ondemand(&config)?;
        Ok(NativeEngine {
            config,
            engine: Arc::clone(&shared.engine),
            profile,
        })
    }

    pub(crate) fn package(&self, wasm: &[u8]) -> Result<Option<Arc<package::Package>>, LoadError> {
        let imports = hd_run::module_imports(wasm).map_err(LoadError::NotHd)?;
        self.package_with_imports(wasm, imports.iter().map(|(m, n)| (m.as_str(), n.as_str())))
    }

    /// Reads the package host contract from `wasm` (only when `summary` says
    /// `hd.capabilities` or `hd.c` is present) and validates every import of an
    /// already-loaded `hd_engine::Module`.
    pub(crate) fn package_for_summary(
        &self,
        wasm: &[u8],
        summary: hd_run::StartupSummary,
        module: &hd_engine::Module,
    ) -> Result<Option<Arc<package::Package>>, LoadError> {
        if !summary.has_capabilities && !summary.has_c_tables {
            if let Some((m, n)) = module
                .imports()
                .map(|i| (i.module(), i.name()))
                .find(|&(m, n)| !supported(m, n, self.profile))
            {
                return Err(LoadError::Engine(unsupported_message(m, n)));
            }
            return Ok(None);
        }
        self.package_with_imports(wasm, module.imports().map(|i| (i.module(), i.name())))
    }

    fn package_with_imports<'a>(
        &self,
        wasm: &[u8],
        mut imports: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<Option<Arc<package::Package>>, LoadError> {
        // The package imports the contract describes are resolved at
        // instantiation, against the embedder's registry, if any.
        let metadata = hd_host_abi::schema::module_metadata(wasm)
            .map_err(|why| LoadError::Engine(format!("invalid package host contract: {why}")))?;
        let c_tables = metadata.c_tables;
        let package = metadata
            .contract
            .map(|contract| Arc::new(package::Package::new(contract, c_tables)));
        if let Some((m, n)) = imports.find(|&(m, n)| {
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
    ) -> Result<NativeInstance, StartError> {
        self.instantiate_host(m, host_of(setup, io, crate::Network::ALL))
    }

    /// [`NativeEngine::instantiate_with`] with an embedder's native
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
    /// `hd.toml`, and an embedder from its own manifest as
    /// an [`hd_run::Consent`].
    pub fn instantiate_with_bindings(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        bindings: crate::native::Bindings,
    ) -> Result<NativeInstance, StartError> {
        self.instantiate_bound(m, setup, io, bindings, crate::Network::ALL)
    }

    /// [`NativeEngine::instantiate_with_bindings`] with the network's providers
    /// that `network` has.
    pub(crate) fn instantiate_bound(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        bindings: crate::native::Bindings,
        network: crate::Network,
    ) -> Result<NativeInstance, StartError> {
        let host = host_of(setup, io, network);
        self.instantiate_native(m, host, Some(bindings), Entry::Main, None)
    }

    /// [`NativeEngine::instantiate_with`], with the run's cancellation,
    /// sampling, native libraries and initial durable-replay phase.
    pub(crate) fn instantiate_run(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        options: &crate::RunOptions<'_>,
        #[cfg(feature = "compiler")] sampling: Option<crate::sampling::Collector>,
    ) -> Result<NativeInstance, StartError> {
        let mut host = host_of(setup, io, options.network);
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
        #[cfg(feature = "compiler")]
        {
            host.sampling = sampling;
        }
        host.workers.ends_with_thread = options.ends_with_thread;
        if !options.c.is_empty() {
            host.c_libraries = Arc::from(options.c);
        }
        if let Some((interrupt, _)) = options.cancel {
            host.interrupt = Some(Arc::clone(&interrupt.flag));
        }
        #[cfg(unix)]
        {
            host.serving = options.serving.cloned();
        }
        let bindings = options.bindings.map(|make| make());
        let mut inst = self.instantiate_native(m, host, bindings, Entry::Main, options.engine)?;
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
    ) -> Result<NativeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Main, None)
    }

    /// A worker instance of `m` (`std-remote.workers.serve`): `hd.init`,
    /// then `hd.worker`.
    pub(crate) fn instantiate_worker(
        &self,
        m: &Module,
        host: Host,
    ) -> Result<NativeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Worker, None)
    }

    /// A step instance of `m` (`std-remote.steps.export`): `hd.init`, then
    /// `hd.step`.
    pub(crate) fn instantiate_step(
        &self,
        m: &Module,
        host: Host,
    ) -> Result<NativeInstance, StartError> {
        self.instantiate_native(m, host, None, Entry::Step, None)
    }

    /// Instantiates a native-pointer [`Module`] (built via
    /// [`hd_engine::Module::from_native`]) in [`crate::host::GuestMemory::Native`]
    /// mode: allocates a compact per-instance [`hd_engine::VmCtx`] with zero
    /// `Heap`/`SharedMemory` reservations, skips `hd:rt` `heap` linking, and
    /// attaches `Host` directly to `VmCtx` (`REPLY_PTR`/`REPLY_LEN`).
    pub fn instantiate_native_os(
        &self,
        m: &Module,
        setup: &HostSetup,
        io: HostIo,
        bindings: Option<crate::native::Bindings>,
    ) -> Result<NativeInstance, StartError> {
        if m.0.vmctx_layout().is_none() {
            return Err(StartError::Engine(
                "instantiate_native_os requires a native-pointer module with VmCtx layout".into(),
            ));
        }
        self.instantiate_native(
            m,
            host_of(setup, io, crate::Network::ALL),
            bindings,
            Entry::Main,
            None,
        )
    }

    fn instantiate_native(
        &self,
        m: &Module,
        mut host: Host,
        bindings: Option<crate::native::Bindings>,
        entry: Entry,
        durable: Option<&crate::host::Wrapped>,
    ) -> Result<NativeInstance, StartError> {
        let poll = match entry {
            Entry::Main => "hd.poll",
            Entry::Worker => "hd.worker",
            Entry::Step => "hd.step",
        };
        let native_os = m.0.vmctx_layout().is_some();
        // A send starts a worker on this module (`std-remote.workers.host`).
        host.workers.spawn = Some(crate::workers::Spawn {
            config: self.config,
            engine: Arc::clone(&self.engine),
            profile: self.profile,
            network: host.network,
            module: Arc::clone(&m.0),
            package: m.2.clone(),
            #[cfg(feature = "compiler")]
            test: None,
            linked: crate::workers::Linked::default(),
        });
        let package = m.2.as_deref();
        // A step instance of a durable run has the run's engine in its host
        // (`StepHost`), which must see each call of the step too.
        let plain_direct = durable.is_none()
            && host.durable.is_none()
            && package.is_none()
            && entry != Entry::Worker
            && host.replay.is_none()
            && host.journal.is_none();
        let mut linker = (!plain_direct).then(|| Linker::new(&self.engine));
        let mut defined = HashSet::default();
        if entry == Entry::Worker {
            // A worker binds no provider: its imports link and trap
            // (`package::define_absent`).
            package::define_absent(
                linker.as_mut().expect("worker linker"),
                &m.0,
                package,
                &mut defined,
            )
            .map_err(StartError::Engine)?;
        } else {
            host.natives = package::preflight(package, bindings, &host.grants.consent)?;
            if package.is_some() {
                let c = package::c_preflight(package, &host.c_libraries, &host.grants.consent)?;
                host.c_providers = c.providers;
                host.c_handles = c.handles;
            }
        }
        let mut store = new_store(&self.engine, host, self.config.epochs)?;
        let instantiated = if let Some(linker) = linker.as_mut() {
            if entry != Entry::Worker {
                package::define(
                    linker,
                    &m.0,
                    package,
                    &mut defined,
                    crate::host::boundary::Parks::Never,
                )?;
            }
            define(linker, &m.0, self.profile, &mut defined).map_err(StartError::Engine)?;
            if !native_os {
                link_heap(linker, &mut store, &m.0).map_err(StartError::Engine)?;
            }
            linker.instantiate(&mut store, &m.0)
        } else {
            let profile = self.profile;
            let pre = hd_engine::InstancePre::direct(&mut store, &m.0, |ctx, import| {
                crate::host::resolve_plain(ctx, &import, profile, native_os)
            });
            pre.and_then(|pre| {
                // No package has a provider here, so the program's threads import the same.
                if native_os && let Some(spawn) = &store.data().workers.spawn {
                    // ruled out: nothing else has set it yet.
                    let _ = spawn.linked.set(Ok(pre.clone()));
                }
                pre.instantiate(&mut store)
            })
        };
        let instance = match instantiated {
            Ok(instance) => instance,
            Err(error)
                if limits::is_heap_exhausted(&error)
                    || matches!(error.downcast_ref::<Stop>(), Some(Stop::TimeLimit)) =>
            {
                let mut stopped = NativeInstance::stopped(store, Arc::clone(&self.engine));
                stopped.trapped(&error);
                return Ok(stopped);
            }
            Err(error) => return Err(StartError::Engine(error.to_string())),
        };
        let linker_kept = linker.filter(|_| durable.is_some());
        let mut run = if native_os {
            NativeInstance::from_native_instance(
                store,
                Arc::clone(&self.engine),
                instance,
                "hd.init",
                poll,
            )?
        } else {
            // A C call's pointer arguments, and the references a native call
            // lends its provider (`module.host.package.native-references`),
            // address the guest heap, which a module exports when it has
            // either.
            store.data_mut().c_heap = instance.get_export(&mut store, "hd.heap");
            NativeInstance::from_instance(
                store,
                Arc::clone(&self.engine),
                instance,
                "hd.init",
                poll,
            )?
        };
        // Wrap durable runs after Wasm instantiation (so a module's `start`
        // section does not hit the durable boundary before `resume_durable`),
        // and keep the linker only for durable runs that may resend calls.
        if let Some(engine) = durable {
            run.wrap(Arc::clone(engine));
            run.linker = linker_kept;
        }
        run.report.clone_from(&m.1);
        Ok(run)
    }
}

/// The host state of one instance of `setup`, its standard streams on `io`.
fn host_of(setup: &HostSetup, io: HostIo, network: crate::Network) -> Host {
    Host::new(
        io,
        setup.args.clone(),
        setup.program.clone(),
        setup.grants.clone(),
        setup.limits.wall_ms,
        network,
    )
}

/// The engine's own form of `config`.
#[must_use]
pub fn engine_config(config: EngineConfig) -> hd_engine::Config {
    let mut c = hd_engine::Config::new();
    c.epoch_interruption(config.epochs)
        .consume_fuel(config.metered)
        .linked(config.linked)
        // A panic report lists every frame (cli.test.report.frame). A frame
        // takes at least 16 bytes of the Wasm stack, so this bound drops none.
        // A backtrace is taken only on a trap, into a vector of this capacity.
        .wasm_backtrace_max_frames(std::num::NonZeroUsize::new(
            (config.max_wasm_stack / 16).max(1),
        ))
        .max_wasm_stack(config.max_wasm_stack)
        .compile_threads(config.compilation_jobs)
        .profiler(config.profiler.map(|profiler| match profiler {
            hd_run::NativeProfiler::PerfMap => hd_engine::Profiler::PerfMap,
            hd_run::NativeProfiler::JitDump => hd_engine::Profiler::JitDump,
        }));
    c
}

/// Returns the store's shared heap, creating one of `ty` on first use and
/// retaining it on `host.workers.heap` for any threads the program spawns.
pub(crate) fn ensure_shared_heap(
    ctx: &mut hd_engine::StoreContextMut<'_, Host>,
    ty: hd_engine::MemoryType,
) -> hd_engine::Result<hd_engine::SharedMemory> {
    if let Some(heap) = ctx.data().workers.heap.clone() {
        return Ok(heap);
    }
    let heap = hd_engine::SharedMemory::new(ctx.engine(), ty)?;
    ctx.data_mut().workers.heap = Some(heap.clone());
    Ok(heap)
}

/// Links the shared heap of a program that starts threads
/// (`module.rt.thread.heap`): the store's own, a thread's, or a new one of
/// the module's import type, which the store keeps for the threads it
/// starts. Nothing for a module that imports no heap.
pub(crate) fn link_heap(
    linker: &mut Linker<Host>,
    store: &mut Store<Host>,
    module: &hd_engine::Module,
) -> Result<(), String> {
    let Some(ty) = module.imports().find_map(|i| {
        (i.module() == "hd:rt" && i.name() == "heap")
            .then(|| i.ty().memory().cloned())
            .flatten()
    }) else {
        return Ok(());
    };
    let mut ctx = hd_engine::AsContextMut::as_context_mut(&mut *store);
    let heap = ensure_shared_heap(&mut ctx, ty).map_err(|e| format!("{e:#}"))?;
    linker
        .define(&mut *store, "hd:rt", "heap", heap)
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// The message of a run that needs epoch checks on code compiled without
/// them: a plain release image's.
pub(crate) const NO_EPOCHS: &str = "this native image was built without the checks that `--time-limit` and `--profile` need; run it with `hd run --release` from its package, which builds one with them, or from a `--format wasm` build";

/// Counts the instructions that a metered store's code ran since the last count.
/// cost: one sum over its instances, for a run under `HD_WORK` alone.
pub(crate) fn count_fuel(mut store: impl hd_engine::AsContextMut<Data = Host>) {
    let mut store = store.as_context_mut();
    // An engine that does not meter has none to give.
    if let Ok(left) = store.get_fuel() {
        let before = std::mem::replace(&mut store.data_mut().fuel, left);
        hd_base::work::add(hd_base::work::Counter::StageFuel, before - left);
    }
}

/// A store of `host` on `engine`, whose code has epoch checks when
/// `epochs` ([`EngineConfig::epochs`]); refused when the host needs them
/// (sampling, a deadline, an interrupt) and the code has none.
pub(crate) fn new_store(
    engine: &Arc<hd_engine::Engine>,
    host: Host,
    epochs: bool,
) -> Result<Store<Host>, StartError> {
    let has_sampling = {
        #[cfg(feature = "compiler")]
        {
            host.sampling.is_some()
        }
        #[cfg(not(feature = "compiler"))]
        {
            false
        }
    };
    if !epochs && (has_sampling || host.has_wall_limit() || host.interrupt.is_some()) {
        return Err(StartError::Refused(NO_EPOCHS.into()));
    }
    // A typed allocation failure of the store's metadata is a startup
    // error, not a guest heap-exhausted panic or a Rust panic.
    let mut store = Store::try_new(engine, host).map_err(|error| {
        StartError::Engine(format!("cannot create the engine's store: {error:#}"))
    })?;
    if engine.counts() {
        let counted = store.set_fuel(u64::MAX);
        counted.map_err(|e| StartError::Engine(format!("{e:#}")))?;
    }
    if !epochs {
        // Nothing outside stops Wasm that computes: no deadline, sampling
        // or interrupt is set (above).
        return Ok(store);
    }
    #[cfg(feature = "compiler")]
    if let Some(samples) = store.data().sampling.clone() {
        crate::sampling::attach(engine, &mut store, samples).map_err(StartError::Engine)?;
        return Ok(store);
    }
    if store.data().has_wall_limit() || store.data().interrupt.is_some() {
        epochs::register(engine).map_err(StartError::Engine)?;
        store.epoch_deadline_callback(|cx| {
            cx.data().check_deadline()?;
            Ok(hd_engine::UpdateDeadline::Continue(1))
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
    pub(crate) Arc<hd_engine::Module>,
    pub(crate) Option<crate::checked_report::Report>,
    pub(crate) Option<Arc<package::Package>>,
);

impl Module {
    /// Wraps a native-pointer [`hd_engine::Module`] (created via
    /// [`hd_engine::Module::from_native`]) for instantiation with
    /// [`NativeEngine::instantiate_native_os`].
    #[must_use]
    pub fn from_native(module: Arc<hd_engine::Module>) -> Self {
        Self(module, None, None)
    }
}

#[cfg(feature = "compiler")]
impl NativeEngine {
    /// The underlying [`hd_engine::Engine`] shared by this `NativeEngine`.
    #[must_use]
    pub fn raw_engine(&self) -> &Arc<hd_engine::Engine> {
        &self.engine
    }
    pub fn load(&self, wasm: &[u8]) -> Result<Module, LoadError> {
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

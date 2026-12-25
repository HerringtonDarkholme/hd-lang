//! A compiler stage ported to hd, called in process (#3389,
//! `hd_driver::selfhost`): a release image linked once per process, then
//! one fresh instance per call. A call is one run of the stage's `main`,
//! which may serve many jobs ([`Stage::start`]).
//!
//! A stage reaches the compiler through its own package host trait
//! (`@host`, `module.host.package.*`), whose native provider the caller
//! registers for each call ([`Stage::call`]). Its columns cross as local
//! references the call lends the provider
//! (`module.host.package.native-references`): the source is written once
//! into a guest list, and each output column is read once from the guest
//! heap, so each crosses with one copy, and no call crosses per token or
//! per node. No host function exists for stages alone.
//!
//! Prior art. Wasmtime's own guidance for a module run per request is an
//! `InstancePre`, which resolves the imports once, so an instantiation
//! only allocates the store and copies the data segments; the test
//! engine (`test_engine/engine.rs`) does the same per case. Zig's
//! bootstrap runs `zig1.wasm` through a small host whose WASI calls copy
//! file bytes in and out of guest memory (`stage1/wasi.c`). The component
//! model's canonical ABI lends a list as its address and length and
//! copies it once (`cabi_realloc`), as a lent reference does here. hd
//! differs in two ways: the stage is compiled by Cranelift to a cached
//! native image instead of being translated to C, and each call gets a
//! fresh instance, so a stage keeps no state between files and a trap
//! poisons one call only.
//!
//! cost: instantiation is O(the module's data segments and imports'
//! table), paid per call, with one provider preflight, O(the stage's
//! contract); the run's own work is the stage's; each column crosses
//! with one copy.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hd_run::{Grants, RunEnd, artifact::Native};

use crate::native::Bindings;
use wasmtime::{InstancePre, Linker};

use crate::host::{Host, HostIo, define};
use crate::instance::WasmtimeInstance;
use crate::run::Shared;
use crate::{Module, RuntimeProfile, WasmtimeEngine, thread_stack};

/// The std host trait a stage may import besides its own package host
/// trait: `Console`, for what it reports on standard error. Every other
/// capability a stage asks for is refused when it loads.
const STAGE_TRAITS: [&str; 1] = ["Console"];

/// Builds a call's native provider registrations, on the thread the call
/// runs on (a provider stays on its instance's thread,
/// `cli.host.package.native-thread`).
pub type Bind = Box<dyn FnOnce() -> Bindings + Send>;

/// A loaded stage: its engine, module and resolved imports, and the
/// threads its calls run on.
pub struct Stage {
    core: Arc<Core>,
    /// Threads with a run's stack, each waiting for its next call. A call
    /// takes one, or starts one when all are busy, and puts it back: a
    /// process starts as many as it makes calls at once, not one per call.
    idle: Arc<Mutex<Vec<Sender<Job>>>>,
}

/// A stage's instance that runs on its own thread, until its `main`
/// returns ([`Stage::start`]).
pub struct StageCall {
    name: String,
    worker: Sender<Job>,
    answered: Receiver<Answer>,
    idle: Arc<Mutex<Vec<Sender<Job>>>>,
}

/// A call's providers, and where its answer goes.
type Job = (Bind, Sender<Answer>);
/// A call's end, times and captured standard error.
type Answer = Result<(RunEnd, StageTimes, Vec<u8>), String>;

struct Core {
    name: String,
    engine: WasmtimeEngine,
    module: Module,
    linked: Linked,
    grants: Grants,
}

enum Linked {
    /// Every import, shared by each call's instance.
    Shared(InstancePre<Host>),
    /// A stage that starts threads: each call adds its own shared heap
    /// (`module.rt.thread.heap`).
    Heap(Linker<Host>),
}

/// What a stage call cost, for `hd_driver`'s measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageTimes {
    /// Store creation and instantiation, in nanoseconds.
    pub start_ns: u64,
    /// `hd.init` and the polls to the stage's end.
    pub run_ns: u64,
}

impl Stage {
    /// Loads the release image `native` of stage `name` and links its
    /// imports once.
    ///
    /// # Safety
    /// As [`crate::load_native`]: the image is one hd built and keeps
    /// unchanged while its code is mapped.
    #[allow(unsafe_code)]
    pub unsafe fn load(name: &str, native: &Native) -> Result<Stage, String> {
        // SAFETY: the caller's contract.
        let (engine, module) = unsafe { crate::precompiled::load_stage(native)? };
        Self::link(name, engine, module)
    }

    /// Compiles `wasm` on the release engine, for a test that has no
    /// image on disk. The image `hd` keeps is [`crate::precompile_stage`]'s of
    /// the same bytes, so the code is the same.
    pub fn compile(name: &str, wasm: &[u8]) -> Result<Stage, String> {
        let engine = crate::precompiled::stage_engine(1, hd_base::work::on())?;
        let compiled = wasmtime::Module::new(&engine.engine, wasm).map_err(|e| format!("{e:#}"))?;
        let package = engine.package(wasm).map_err(|e| match e {
            hd_run::LoadError::NotHd(m) | hd_run::LoadError::Engine(m) => m,
        })?;
        let module = Module(Arc::new(compiled), None, package);
        Self::link(name, engine, module)
    }

    fn link(name: &str, engine: WasmtimeEngine, module: Module) -> Result<Stage, String> {
        for import in module.0.imports() {
            let m = import.module();
            let key = m.strip_prefix("hd:").unwrap_or(m);
            if key != "rt"
                && key != "prim"
                && !key.starts_with("pkg:")
                && !STAGE_TRAITS.contains(&key)
            {
                return Err(format!(
                    "the `{name}` stage imports `{m}` `{}`; a stage reaches the compiler only through its package host trait",
                    import.name()
                ));
            }
        }
        let _span = hd_base::trace::span("phase", || format!("stage {name} link"));
        let mut linker = Linker::new(&engine.engine);
        let mut defined = hd_base::HashSet::default();
        crate::host::package::define(&mut linker, &module.0, module.2.as_deref(), &mut defined)
            .map_err(start_error)?;
        define(
            &mut linker,
            &module.0,
            RuntimeProfile::Default,
            &mut defined,
        )?;
        let heap = module.0.imports().any(|i| i.ty().memory().is_some());
        let prepared = if heap {
            Linked::Heap(linker)
        } else {
            Linked::Shared(
                linker
                    .instantiate_pre(&module.0)
                    .map_err(|e| format!("{e:#}"))?,
            )
        };
        // Every trait but the stage's streams is totally denied, so a
        // stage that reached one anyway sees `NotGranted`.
        // Its own host trait is the one the compiler provides, so the
        // stage consents to it, as an app's manifest does.
        let own = module.2.iter().flat_map(|p| {
            p.contract()
                .interfaces
                .iter()
                .filter(|i| !i.handle)
                .flat_map(|i| i.selectors.iter())
                .map(|s| (s.clone(), hd_run::GrantValue::All))
        });
        let table: Vec<(String, hd_run::GrantValue)> = hd_host_abi::TABLE
            .iter()
            .filter(|t| !STAGE_TRAITS.contains(&t.key))
            .map(|t| (t.key.to_owned(), hd_run::GrantValue::Deny))
            .chain(own)
            .collect();
        let here = std::path::Path::new("");
        Ok(Stage {
            core: Arc::new(Core {
                name: name.to_owned(),
                engine,
                module,
                linked: prepared,
                grants: Grants::resolve(&table, here, &[], here),
            }),
            idle: Arc::default(),
        })
    }

    /// Runs the stage once, with the providers `bind` registers, and
    /// returns what its parts cost, or why the run did not end with
    /// status 0, with its standard error. What the stage gave back is
    /// the providers' to keep.
    pub fn call(&self, bind: Bind) -> Result<StageTimes, String> {
        self.start(bind)?.finish()
    }

    /// Starts the stage with the providers `bind` registers, and returns
    /// while it runs, so this thread can serve what a provider asks of it.
    pub fn start(&self, bind: Bind) -> Result<StageCall, String> {
        let name = &self.core.name;
        let worker = self.worker()?;
        let (answer, answered) = channel();
        worker
            .send((bind, answer))
            .map_err(|_| format!("the `{name}` stage's thread ended"))?;
        Ok(StageCall {
            name: name.clone(),
            worker,
            answered,
            idle: Arc::clone(&self.idle),
        })
    }

    /// The contract of the stage's package host traits, which a call's
    /// [`Bindings`] are made for.
    #[must_use]
    pub fn contract(&self) -> Option<&hd_host_abi::schema::Contract> {
        self.core
            .module
            .2
            .as_deref()
            .map(crate::host::package::Package::contract)
    }

    /// An idle call thread, or a new one. Wasm runs on its thread's
    /// native stack, so each gets the stack a run gets (`thread_stack`),
    /// whatever thread asked; it ends when the stage is dropped.
    fn worker(&self) -> Result<Sender<Job>, String> {
        if let Some(worker) = self
            .idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()
        {
            return Ok(worker);
        }
        let (jobs, next) = channel::<Job>();
        let core = Arc::clone(&self.core);
        std::thread::Builder::new()
            .name(format!("hd-stage-{}", core.name))
            .stack_size(thread_stack(&core.engine.config))
            // cost: one thread per process, reused by every call (one per
            // call made at once, when callers overlap).
            .spawn(move || {
                let mut job = hd_base::work::waiting(|| next.recv());
                while let Ok((bind, answer)) = job {
                    let ended = core.call(bind);
                    job = hd_base::work::waiting(|| {
                        let _ = answer.send(ended);
                        next.recv()
                    });
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(jobs)
    }
}

impl StageCall {
    /// Waits for the run's end: [`Stage::call`]'s answer.
    pub fn finish(self) -> Result<StageTimes, String> {
        let name = &self.name;
        let ran = self
            .answered
            .recv()
            .map_err(|_| format!("the `{name}` stage's thread panicked"))?;
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.worker);
        let (end, times, mut stderr) = ran?;
        match end {
            RunEnd::Exit(0) => Ok(times),
            other => {
                let status = other.report(|text| stderr.extend_from_slice(text.as_bytes()))?;
                Err(format!(
                    "the `{name}` stage ended with status {status}: {}",
                    String::from_utf8_lossy(&stderr).trim_end()
                ))
            }
        }
    }
}

impl Core {
    /// One call on this thread: a fresh instance with `bind`'s providers.
    fn call(&self, bind: Bind) -> Answer {
        let err = Shared::default();
        let io = HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(err.clone()),
            input: None,
        };
        let mut host = Host::new(io, Vec::new(), self.name.clone(), self.grants.clone(), None);
        host.natives = crate::host::package::preflight(
            self.module.2.as_deref(),
            Some(bind()),
            &host.grants.consent,
        )
        .map_err(start_error)?;
        let (end, times) = self.run(host)?;
        Ok((end, times, err.take()))
    }

    fn run(&self, mut host: Host) -> Result<(RunEnd, StageTimes), String> {
        let started = std::time::Instant::now();
        host.workers.spawn = Some(crate::workers::Spawn {
            config: self.engine.config,
            engine: Arc::clone(&self.engine.engine),
            profile: RuntimeProfile::Default,
            module: Arc::clone(&self.module.0),
            package: self.module.2.clone(),
            test: None,
        });
        let mut store = crate::new_store(&self.engine.engine, host, self.engine.config.epochs)
            .map_err(|e| format!("{e:?}"))?;
        let metered = self.engine.config.metered;
        if metered {
            store.set_fuel(u64::MAX).map_err(|e| format!("{e:#}"))?;
        }
        let instance = match &self.linked {
            Linked::Shared(pre) => pre.instantiate(&mut store),
            Linked::Heap(linker) => {
                let mut linker = linker.clone();
                crate::engine::link_heap(&mut linker, &mut store, &self.module.0)
                    .map_err(wasmtime::Error::msg)
                    .and_then(|()| linker.instantiate(&mut store, &self.module.0))
            }
        }
        .map_err(|e| format!("cannot instantiate the `{}` stage: {e:#}", self.name))?;
        // The references a call lends its provider address the guest heap.
        store.data_mut().c_heap = instance.get_export(&mut store, "hd.heap");
        let mut inst = WasmtimeInstance::from_instance(
            store,
            Arc::clone(&self.engine.engine),
            instance,
            "hd.init",
            "hd.poll",
        )
        .map_err(|e| format!("{e:?}"))?;
        let start_ns = elapsed(started);
        let end = match hd_run::Instance::init(&mut inst) {
            RunEnd::Exit(0) => hd_run::drive(&mut inst, usize::MAX),
            other => other,
        };
        if metered {
            let left = inst.store.get_fuel().map_err(|e| format!("{e:#}"))?;
            hd_base::work::add(hd_base::work::Counter::StageFuel, u64::MAX - left);
        }
        // Its end flushes the output the stage held.
        drop(inst);
        let run_ns = elapsed(started) - start_ns;
        Ok((end, StageTimes { start_ns, run_ns }))
    }
}

/// A refused or failed start's message.
fn start_error(e: hd_run::StartError) -> String {
    match e {
        hd_run::StartError::Refused(m) | hd_run::StartError::Engine(m) => m,
    }
}

fn elapsed(since: std::time::Instant) -> u64 {
    u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

//! A compiler stage ported to hd, called in process (#3389,
//! `hd_driver::selfhost`): a release image linked once per process, then
//! one fresh instance per call.
//!
//! The call takes the stage's input frame and returns its output frame
//! (`hd_syntax::frame`) over the ordinary exchange-buffer ABI: the frame
//! is the instance's standard input, already in memory, which one
//! `StdinHandle.read` takes whole on the instance's thread (no reader
//! thread, `Reactor::preload`), and the stage writes its answer with one
//! `Write.write` to standard output. No call crosses per token or per
//! node, and no host function exists for stages alone.
//!
//! Prior art. Wasmtime's own guidance for a module run per request is an
//! `InstancePre`, which resolves the imports once, so an instantiation
//! only allocates the store and copies the data segments; the test
//! engine (`test_engine/engine.rs`) does the same per case. Zig's
//! bootstrap runs `zig1.wasm` through a small host whose WASI calls copy
//! file bytes in and out of guest memory (`stage1/wasi.c`), as standard
//! input and output do here. hd differs in two ways: the stage is
//! compiled by Cranelift to a cached native image instead of being
//! translated to C, and each call gets a fresh instance, so a stage keeps
//! no state between files and a trap poisons one call only.
//!
//! cost: instantiation is O(the module's data segments and imports'
//! table), paid per call; the run's own work is the stage's; the frames
//! cross with O(frame bytes) copies (the exchange buffer, the guest heap
//! and the captured output), none per element.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hd_run::{Grants, RunEnd, artifact::Native};
use wasmtime::{InstancePre, Linker};

use crate::host::{Host, HostIo, define};
use crate::instance::WasmtimeInstance;
use crate::run::Shared;
use crate::{Module, RuntimeProfile, WasmtimeEngine, thread_stack};

/// The host traits a stage may import: its two streams. Every other
/// capability a stage asks for is refused when it loads.
const STAGE_TRAITS: [&str; 2] = ["Console", "ConsoleInput"];

/// A loaded stage: its engine, module and resolved imports, and the
/// threads its calls run on.
pub struct Stage {
    core: Arc<Core>,
    /// Threads with a run's stack, each waiting for its next call. A call
    /// takes one, or starts one when all are busy, and puts it back: a
    /// process starts as many as it makes calls at once, not one per call.
    idle: Mutex<Vec<Sender<Job>>>,
}

/// A call's input frame, and where its answer goes.
type Job = (Vec<u8>, Sender<Answer>);
/// A call's end, times and captured streams.
type Answer = Result<(RunEnd, StageTimes, Vec<u8>, Vec<u8>), String>;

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
        let (engine, module) = unsafe { crate::precompiled::load(native)? };
        Self::link(name, engine, module)
    }

    /// Compiles `wasm` on the release engine, for a test that has no
    /// image on disk. The image `hd` keeps is [`crate::precompile`]'s of
    /// the same bytes, so the code is the same.
    pub fn compile(name: &str, wasm: &[u8]) -> Result<Stage, String> {
        let engine = crate::precompiled::engine(1, false)?;
        let compiled = wasmtime::Module::new(&engine.engine, wasm).map_err(|e| format!("{e:#}"))?;
        let package = engine.package(wasm).map_err(|e| match e {
            hd_run::LoadError::NotHd(m) | hd_run::LoadError::Engine(m) => m,
        })?;
        let module = Module(Arc::new(compiled), None, package);
        Self::link(name, engine, module)
    }

    fn link(name: &str, engine: WasmtimeEngine, module: Module) -> Result<Stage, String> {
        if module.2.is_some() {
            return Err(format!(
                "the `{name}` stage declares package host traits; a stage reads only its input frame"
            ));
        }
        for import in module.0.imports() {
            let m = import.module();
            let key = m.strip_prefix("hd:").unwrap_or(m);
            if key != "rt" && key != "prim" && !STAGE_TRAITS.contains(&key) {
                return Err(format!(
                    "the `{name}` stage imports `{m}` `{}`; a stage reads only its input frame and writes only its output frame",
                    import.name()
                ));
            }
        }
        let _span = hd_base::trace::span("phase", || format!("stage {name} link"));
        let mut linker = Linker::new(&engine.engine);
        define(
            &mut linker,
            &module.0,
            RuntimeProfile::Default,
            &mut hd_base::HashSet::default(),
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
        let table: Vec<(String, hd_run::GrantValue)> = hd_host_abi::TABLE
            .iter()
            .filter(|t| !STAGE_TRAITS.contains(&t.key))
            .map(|t| (t.key.to_owned(), hd_run::GrantValue::Deny))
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
            idle: Mutex::new(Vec::new()),
        })
    }

    /// Runs the stage on `input`, its input frame, and returns its output
    /// frame, or why the run did not end with status 0, with its
    /// standard error.
    pub fn call(&self, input: Vec<u8>) -> Result<Vec<u8>, String> {
        self.call_timed(input).map(|(out, _)| out)
    }

    /// [`Self::call`] and what its parts cost.
    pub fn call_timed(&self, input: Vec<u8>) -> Result<(Vec<u8>, StageTimes), String> {
        let name = &self.core.name;
        let worker = self.worker()?;
        let (answer, answered) = channel();
        worker
            .send((input, answer))
            .map_err(|_| format!("the `{name}` stage's thread ended"))?;
        let ran = answered
            .recv()
            .map_err(|_| format!("the `{name}` stage's thread panicked"))?;
        self.idle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(worker);
        let (end, times, out, mut stderr) = ran?;
        match end {
            RunEnd::Exit(0) => Ok((out, times)),
            other => {
                let status = other.report(|text| stderr.extend_from_slice(text.as_bytes()))?;
                Err(format!(
                    "the `{name}` stage ended with status {status}: {}",
                    String::from_utf8_lossy(&stderr).trim_end()
                ))
            }
        }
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
                while let Ok((input, answer)) = next.recv() {
                    let _ = answer.send(core.call(input));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(jobs)
    }
}

impl Core {
    /// One call on this thread: a fresh instance over `input`.
    fn call(&self, input: Vec<u8>) -> Answer {
        let (out, err) = (Shared::default(), Shared::default());
        let io = HostIo {
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            input: None,
        };
        let mut host = Host::new(io, Vec::new(), self.name.clone(), self.grants.clone(), None);
        host.reactor.preload(input);
        let (end, times) = self.run(host)?;
        Ok((end, times, out.take(), err.take()))
    }

    fn run(&self, mut host: Host) -> Result<(RunEnd, StageTimes), String> {
        let started = std::time::Instant::now();
        host.workers.spawn = Some(crate::workers::Spawn {
            config: self.engine.config,
            engine: Arc::clone(&self.engine.engine),
            profile: RuntimeProfile::Default,
            module: Arc::clone(&self.module.0),
            package: None,
            test: None,
        });
        let mut store = crate::new_store(&self.engine.engine, host, self.engine.config.epochs)
            .map_err(|e| format!("{e:?}"))?;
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
        // Its end flushes the output the stage held.
        drop(inst);
        let run_ns = elapsed(started) - start_ns;
        Ok((end, StageTimes { start_ns, run_ns }))
    }
}

fn elapsed(since: std::time::Instant) -> u64 {
    u64::try_from(since.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

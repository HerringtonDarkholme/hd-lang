//! The engines' half of the run of a package's test cases
//! (`docs/compiler/engines-and-test-runner.md` §19). The program `hd` chooses
//! the cases, says what each may do and judges its result; here they run, on a
//! thread beside the program, and [`tested`] gives what happens as it happens,
//! in the order the workers finish in (`selfhost/src/command/test_run.hd` says
//! what each job holds).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::Host;

use crate::Wall;
use crate::asked::whole;
use crate::engine::EngineKind;
use crate::test_cmd::{Package, flag, package};

#[cfg(feature = "wasmtime")]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "test_run"]
mod on_wasmtime {
    use crate::engine::on_wasmtime as engine;
    use hd_run_wasmtime as host;
    #[path = "in_process.rs"]
    mod in_process;
    pub(super) use in_process::Run;
}
#[cfg(not(feature = "wasmtime"))]
use absent as on_wasmtime;
#[cfg(native_engine)]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "test_run"]
mod on_native {
    use crate::engine::on_native as engine;
    use hd_run_native as host;
    #[path = "in_process.rs"]
    mod in_process;
    pub(super) use in_process::Run;
}
#[cfg(not(native_engine))]
use absent as on_native;
#[cfg(not(native_engine))]
mod absent;

/// The kinds of the events of a run.
const END: u8 = 0;
#[cfg(feature = "wasmtime")]
const CASE: u8 = 1;
const FAILED: u8 = 2;
const LINE: u8 = 3;
const CLOSED: u8 = 4;

/// What happens in the run of this process.
static EVENTS: Mutex<Option<mpsc::Receiver<Vec<u8>>>> = Mutex::new(None);

/// Where a run says what happens. The program has ended when nothing hears.
#[derive(Clone)]
struct Tell(mpsc::Sender<Vec<u8>>);

impl Tell {
    fn event(&self, kind: u8, rest: impl FnOnce(&mut Writer)) {
        let mut event = Writer::default();
        event.u8(kind);
        rest(&mut event);
        drop(self.0.send(event.bytes));
    }
}

/// Starts `run` on a thread of its own, once the reports of the build are
/// printed (`crate::publish_last`).
fn start(
    run: impl FnOnce(&Tell) -> Result<(), String> + Send + 'static,
) -> Result<Vec<u8>, String> {
    let (tell, events) = mpsc::channel();
    *EVENTS.lock().unwrap_or_else(PoisonError::into_inner) = Some(events);
    // cost: one thread for each run of test cases.
    std::thread::Builder::new()
        .stack_size(hd_driver::sched::pool::WORKER_STACK)
        .spawn(move || {
            crate::join_publishing();
            let tell = Tell(tell);
            if let Err(why) = run(&tell) {
                tell.event(FAILED, |w| w.str(&why));
            }
            tell.event(END, |_| ());
        })
        .map_err(|e| format!("cannot start the tests: {e}"))?;
    Ok(Vec::new())
}

/// `test run`: runs cases on the package's engine, which is in this process.
pub(crate) fn here(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package(r.u32())?;
    if package.engine() == EngineKind::Native {
        let run = on_native::Run::read(package, r)?;
        whole(r)?;
        return start(move |tell| run.go(tell));
    }
    let run = on_wasmtime::Run::read(package, r)?;
    whole(r)?;
    start(move |tell| run.go(tell))
}

/// `test node`: runs the cases that the program `hd` wrote in a directory,
/// where the test programs go too.
pub(crate) fn on_node(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package(r.u32())?;
    let property = flag(r);
    let directory = PathBuf::from(r.str());
    let programs: Vec<_> = (0..r.count()).map(|_| r.u32() as usize).collect();
    whole(r)?;
    start(move |tell| {
        let write = |name: &str, wasm: &[u8]| {
            let path = directory.join(name);
            std::fs::write(&path, wasm).map_err(|e| format!("{}: {e}", path.display()))
        };
        if property {
            write("engine.wasm", &property_engine(&package)?)?;
        }
        for (i, program) in programs.into_iter().enumerate() {
            write(&format!("program-{i}.wasm"), module(&package, program)?)?;
        }
        let closed = crate::node::run_batch(&directory, package.root(), &mut |line| {
            tell.event(LINE, |w| w.str(line));
        })?;
        tell.event(CLOSED, |w| {
            w.u8(closed.code.is_some().into());
            if let Some(code) = closed.code {
                w.u64(i64::from(code).cast_unsigned());
            }
            w.str(&closed.status);
            w.str(&closed.stderr);
        });
        Ok(())
    })
}

/// `tested`: what happened in the run since the last one, waiting until
/// something has.
pub(crate) fn tested(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    whole(r)?;
    let mut held = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
    let events = held.take().ok_or("internal: no cases run")?;
    let mut out = Vec::new();
    let mut last = events.recv();
    // A run that ends without its last event panicked, and said so.
    let mut ended = last.is_err();
    while let Ok(event) = last {
        ended = event.first() == Some(&END);
        out.extend(event);
        last = events.try_recv().map_err(|_| mpsc::RecvError);
    }
    if out.is_empty() {
        return Err("internal: the run of the tests ended".to_owned());
    }
    if !ended {
        *held = Some(events);
    }
    Ok(out)
}

/// The module of a test program.
fn module(package: &Package, program: usize) -> Result<&[u8], String> {
    let built = package.built.get(program);
    let wasm = built.and_then(|built| built.wasm.as_deref());
    wasm.ok_or_else(|| "internal: a test program was not built".to_owned())
}

/// The property engine (`std.testing.engine`), built once per toolchain and
/// kept in the cache.
fn property_engine(package: &Package) -> Result<Arc<[u8]>, String> {
    let clock = Wall(Instant::now());
    let none = hd_project::MemorySources::default();
    let store = crate::disk_store();
    let host = Host {
        std: package.std(),
        render_tir: &[],
        sources: &none,
        store: &store,
        clock: &clock,
        executor: crate::executor(),
    };
    hd_driver::engine_wasm(&host, hd_driver::OptLevel::Optimized)
}

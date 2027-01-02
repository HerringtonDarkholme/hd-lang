//! The engines' half of the run of a package's test cases
//! (`docs/compiler/engines-and-test-runner.md` §19). The program `hd` chooses
//! the cases, says what each may do, has the state of each and judges its result;
//! here their bodies run, on threads beside the program, and [`tested`] gives what
//! happens as it happens, in the order the workers finish in, and hands on what
//! the program answers (`selfhost/src/command/test_run.hd` says what each job
//! holds).

use std::path::PathBuf;
use std::sync::{Mutex, mpsc};

use hd_base::wire::{Reader, Writer};

use crate::asked::talk::look;
use crate::asked::{Dispatch, flag, module, whole};
use crate::lock;
use crate::test_cmd::package;

mod in_process;

/// The kinds of the events of a run, beside those of `hd_host::testing`.
const END: u8 = 0;
const FAILED: u8 = 2;
const LINE: u8 = 3;
const CLOSED: u8 = 4;

/// What happens in the run of this process.
static EVENTS: Mutex<Option<Events>> = Mutex::new(None);

struct Events {
    heard: mpsc::Receiver<Vec<u8>>,
    /// The workers, which wait for answers.
    workers: Vec<mpsc::Sender<Vec<u8>>>,
}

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

/// Starts `run` on a thread of its own, beside which what the build made reaches
/// the disk: its reports are printed (`crate::publish_last`). Each of `workers`
/// workers gets the answers to what it asks.
fn start(
    workers: usize,
    run: impl FnOnce(&Tell, Vec<mpsc::Receiver<Vec<u8>>>) -> Result<(), String> + Send + 'static,
) -> Result<Vec<u8>, String> {
    let (tell, heard) = mpsc::channel();
    let (workers, answers) = (0..workers).map(|_| mpsc::channel()).unzip();
    *lock(&EVENTS) = Some(Events { heard, workers });
    // cost: one thread for each run of test cases.
    std::thread::Builder::new()
        .stack_size(crate::WORKER_STACK)
        .spawn(move || {
            let tell = Tell(tell);
            if let Err(why) = run(&tell, answers) {
                tell.event(FAILED, |w| w.str(&why));
            }
            tell.event(END, |_| ());
        })
        .map_err(|e| format!("cannot start the tests: {e}"))?;
    Ok(Vec::new())
}

/// `test run`: runs cases on the package's engine, which is in this process.
pub(crate) fn here(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    skip_used(r);
    let run = in_process::Run::read(package, r)?;
    whole(r)?;
    start(run.workers(), move |tell, answers| run.go(tell, answers))
}

/// `test node`: runs the cases that the program `hd` wrote in a directory,
/// where the test programs go too.
pub(crate) fn on_node(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    skip_used(r);
    let property = flag(r).then(|| module(r)).transpose()?;
    let directory = PathBuf::from(r.str());
    let programs: Vec<_> = (0..r.count()).map(|_| r.u32() as usize).collect();
    whole(r)?;
    start(0, move |tell, _| {
        let write = |name: &str, wasm: &[u8]| {
            let path = directory.join(name);
            std::fs::write(&path, wasm).map_err(|e| format!("{}: {e}", path.display()))
        };
        if let Some(engine) = property {
            write("engine.wasm", engine.wasm()?)?;
        }
        for (i, at) in programs.into_iter().enumerate() {
            let module = package
                .built
                .get(at)
                .and_then(|built| built.module.as_ref());
            let module = module.ok_or("internal: a test program was not built")?;
            write(&format!("program-{i}.wasm"), module.wasm()?)?;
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

/// `tested`: hands the program's answers to the workers that wait for them, and
/// gives what happened in the run since the last one, waiting until something has.
///
/// cost: what a worker asks next after an answer comes at once, and is looked for
/// here; else one thread that waits.
pub(crate) fn tested(r: &mut Reader<'_>) -> Dispatch {
    let Some(events) = lock(&EVENTS).take() else {
        return Dispatch::Now(Err("internal: no cases run".to_owned()));
    };
    let answers: Vec<_> = (0..r.count())
        .map(|_| (r.u32() as usize, r.blob().to_vec()))
        .collect();
    if let Err(why) = whole(r) {
        return Dispatch::Now(Err(why));
    }
    let answered = !answers.is_empty();
    for (worker, answer) in answers {
        if let Some(worker) = events.workers.get(worker) {
            // ruled out: a worker that waits has the other end.
            let _ = worker.send(answer);
        }
    }
    match answered.then(|| look(&events.heard)).flatten() {
        Some(first) => Dispatch::Now(events.since(Some(first))),
        None => Dispatch::Later(Box::new(move || {
            let first = events.heard.recv().ok();
            events.since(first)
        })),
    }
}

impl Events {
    /// `first`, and what else has happened; none when the run is over.
    fn since(self, first: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
        // A run that ends without its last event panicked, and said so.
        let mut ended = first.is_none();
        let mut out = Vec::new();
        for event in first.into_iter().chain(self.heard.try_iter()) {
            ended |= event.first() == Some(&END);
            out.extend(event);
        }
        if out.is_empty() {
            return Err("internal: the run of the tests ended".to_owned());
        }
        if !ended {
            *lock(&EVENTS) = Some(self);
        }
        Ok(out)
    }
}

/// The programs and the other modules that a run has, which it starts with: the program
/// `hd` has given their code where it compiles (`selfhost/src/unified/inside.hd`).
fn skip_used(r: &mut Reader<'_>) {
    for _ in 0..r.count() {
        let _ = r.u32();
    }
    for _ in 0..r.count() {
        let _ = r.u64();
    }
}

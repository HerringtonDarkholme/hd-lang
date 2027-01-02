//! The engines' half of the run of a package's test cases
//! (`docs/compiler/engines-and-test-runner.md` §19). The program `hd` chooses
//! the cases, says what each may do, has the state of each and judges its result;
//! here their bodies run, on threads beside the program, and [`tested`] gives what
//! happens as it happens, in the order the workers finish in, and hands on what
//! the program answers (`selfhost/src/command/test_run.hd` says what each job
//! holds).

use std::sync::{Arc, Mutex, mpsc};

use hd_base::wire::{Reader, Writer};

use crate::asked::talk::look;
use crate::asked::{Dispatch, Reply, whole};
use crate::lock;
use crate::test_cmd::package;

mod in_process;

/// The kinds of the events of a run, beside those of `hd_host::testing`.
const END: u8 = 0;
const FAILED: u8 = 2;
#[cfg(windows)]
const LINE: u8 = 3;
#[cfg(windows)]
const CLOSED: u8 = 4;

/// What happens in the run of this process, and its workers, which wait for answers.
struct Events {
    heard: Mutex<Heard>,
    workers: Vec<mpsc::Sender<Vec<u8>>>,
}

/// What the program has not taken yet, or how it gets what comes next: never both.
#[derive(Default)]
struct Heard {
    events: Vec<u8>,
    program: Option<Reply>,
    /// Nothing more happens.
    over: bool,
}

static EVENTS: Mutex<Option<Arc<Events>>> = Mutex::new(None);

/// Where a run says what happens.
#[derive(Clone)]
struct Tell(Arc<Events>);

impl Tell {
    fn event(&self, kind: u8, rest: impl FnOnce(&mut Writer)) {
        let mut event = Writer::default();
        event.u8(kind);
        rest(&mut event);
        self.tell(event.bytes);
    }

    /// Gives the program `event` if it waits, and else leaves it there.
    ///
    /// cost: one wake, of the program itself, for what comes while it waits.
    fn tell(&self, event: Vec<u8>) {
        let mut heard = lock(&self.0.heard);
        if let Some(program) = heard.program.take() {
            drop(heard);
            program(Ok(event));
        } else {
            heard.events.extend(event);
        }
    }
}

/// Ends what a run says, also when it panicked, and said so.
struct Ends(Tell);

impl Drop for Ends {
    fn drop(&mut self) {
        let mut heard = lock(&self.0.0.heard);
        heard.over = true;
        let program = heard.program.take();
        drop(heard);
        if let Some(program) = program {
            program(ended());
        }
    }
}

fn ended() -> Result<Vec<u8>, String> {
    Err("internal: the run of the tests ended".to_owned())
}

/// Starts `run` on a thread of its own, beside which what the build made reaches
/// the disk: its reports are printed (`crate::publish_last`). Each of `workers`
/// workers gets the answers to what it asks.
fn start(
    workers: usize,
    run: impl FnOnce(&Tell, Vec<mpsc::Receiver<Vec<u8>>>) -> Result<(), String> + Send + 'static,
) -> Result<Vec<u8>, String> {
    let (workers, answers) = (0..workers).map(|_| mpsc::channel()).unzip();
    let events = Arc::new(Events {
        heard: Mutex::default(),
        workers,
    });
    *lock(&EVENTS) = Some(Arc::clone(&events));
    let ends = Ends(Tell(events));
    // cost: one thread for each run of test cases.
    std::thread::Builder::new()
        .stack_size(crate::WORKER_STACK)
        .spawn(move || {
            let ends = ends;
            let tell = &ends.0;
            if let Err(why) = run(tell, answers) {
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
    // The programs that it runs, which the program `hd` has given their code
    // (`selfhost/src/unified/inside.hd`).
    for _ in 0..r.count() {
        let _ = r.u32();
    }
    let run = in_process::Run::read(package, r)?;
    whole(r)?;
    start(run.workers(), move |tell, answers| run.go(tell, answers))
}

/// `node test`: runs the cases of a package on Node.
#[cfg(windows)]
pub(crate) fn on_node(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let command = crate::node::windows::batch(r)?;
    start(0, move |tell, _| {
        let closed = crate::node::windows::run_batch(command, &mut |line| {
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
/// here; else no thread waits, as the worker itself gives the program its message.
pub(crate) fn tested(r: &mut Reader<'_>) -> Dispatch {
    let Some(events) = lock(&EVENTS).clone() else {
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
    if answered && let Some(first) = look(|| events.take()) {
        return Dispatch::Now(first);
    }
    Dispatch::When(Box::new(move |program| {
        let mut heard = lock(&events.heard);
        match heard.take() {
            None => heard.program = Some(program),
            Some(there) => {
                drop(heard);
                program(there);
            }
        }
    }))
}

impl Events {
    fn take(&self) -> Option<Result<Vec<u8>, String>> {
        lock(&self.heard).take()
    }
}

impl Heard {
    /// What has happened, if anything has.
    fn take(&mut self) -> Option<Result<Vec<u8>, String>> {
        if self.events.is_empty() {
            return self.over.then(ended);
        }
        Some(Ok(std::mem::take(&mut self.events)))
    }
}

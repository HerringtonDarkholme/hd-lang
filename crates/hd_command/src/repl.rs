//! The session of a REPL (spec `cli.repl.*`, docs/compiler/live-execution.md)
//! for the program `hd`, which builds the inputs and says what to run
//! (`selfhost/src/unified/repl_desk.hd` has the jobs): the engine's session in this
//! process, which holds the record of their host calls. On Node that session is
//! a process of the program `hd`.
//!
//! A session has a thread, with the stack a guest needs, that does one job at a
//! time. On a terminal Ctrl-C interrupts the input that runs through the
//! session's [`hd_host::Stopper`]: an input that computes is stopped
//! (`cli.repl.stop`), and one that waits on the host is cancelled at once,
//! running its `defer` suites (`cli.repl.cancel`). The session picks which by
//! the input's state.

use std::io::Write as _;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use hd_base::wire::{Reader, Writer};
use hd_run::{RunEnd, artifact::Image, journal::End};

use crate::asked;
use crate::asked::talk::Talk;
use crate::engine::EngineKind;
use crate::engine::{Session, Stop};
use crate::lock;
use crate::prompt::Prompt;

/// Ctrl-C reaches the process as SIGINT only while an input compiles or runs:
/// at the prompt the line editor reads it as a key. The handler stops or
/// cancels the input and never ends the process; any stale stop is cleared
/// when the session takes the next line at the prompt (#3413).
fn on_interrupt(stopper: Arc<dyn Stop>) -> Box<dyn std::any::Any + Send> {
    let kinds = [hd_run::signals::Kind::Interrupt];
    match hd_run::signals::fallback(&kinds, move |_| stopper.stop()) {
        Ok(subscription) => Box::new(subscription),
        Err(error) => {
            eprintln!("warning: Ctrl-C cannot stop an input: {error}");
            Box::new(())
        }
    }
}

/// The session of one run of the program `hd`, and the terminal's editor.
#[derive(Default)]
pub(crate) struct Desk {
    running: Mutex<Option<Running>>,
    prompt: Prompt,
    /// What the guests that run here ask the program.
    pub(crate) talk: Arc<Talk>,
}

/// A job, and where its answer goes: none to the one that ends the session.
type Asked = (Vec<u8>, mpsc::Sender<Result<Option<Vec<u8>>, String>>);

struct Running {
    jobs: mpsc::Sender<Asked>,
    thread: JoinHandle<()>,
    stopper: Option<Arc<dyn Stop>>,
}

impl Desk {
    /// Has the terminal's editor go on (`Launcher.prompt!`).
    pub(crate) fn prompt(&self, said: Vec<u8>) -> Result<Vec<u8>, String> {
        // Clear any stop left over while idle or from a failed compile before
        // taking a new line; once Enter leaves raw mode, a Ctrl-C pressed
        // while the line compiles stays set until the input runs (#3413).
        if said.first() == Some(&0)
            && let Some(running) = lock(&self.running).as_ref()
            && let Some(stopper) = &running.stopper
        {
            stopper.clear();
        }
        self.prompt.answer(said)
    }

    /// Starts a session on `kind`.
    pub(crate) fn open(&self, kind: EngineKind, terminal: bool) -> Result<Vec<u8>, String> {
        let (jobs, asked) = mpsc::channel::<Asked>();
        let (start, started) = mpsc::channel::<Result<Option<Arc<dyn Stop>>, String>>();
        let records = Arc::new(Mutex::new(self.talk.stage()));
        let thread = std::thread::Builder::new()
            .name("hd-repl".into())
            .stack_size(kind.worker_stack().unwrap_or(8 * 1024 * 1024))
            // cost: one thread for each session.
            .spawn(move || {
                let mut session = match crate::engine::session(kind, records) {
                    Ok(session) => session,
                    Err(e) => {
                        let _ = start.send(Err(e));
                        return;
                    }
                };
                let stopper = session.as_ref().map(|session| session.stopper());
                let _stops = stopper
                    .as_ref()
                    .filter(|_| terminal)
                    .map(|stopper| on_interrupt(stopper.clone()));
                let _ = start.send(Ok(stopper));
                for (job, answer) in asked {
                    let session = session.as_deref_mut().ok_or_else(|| ON_NODE.to_owned());
                    if answer.send(session.and_then(|s| guest(s, &job))).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the session thread: {e}"))?;
        let stopper = (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        *lock(&self.running) = Some(Running {
            jobs,
            thread,
            stopper,
        });
        Ok(Vec::new())
    }

    /// The answer to a job of the session, which `close` ends.
    pub(crate) fn answer(&self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        let ended = || "the session ended".to_owned();
        let answer = {
            let running = lock(&self.running);
            let (send, answer) = mpsc::channel();
            let running = running.as_ref().ok_or_else(ended)?;
            running.jobs.send((job, send)).map_err(|_| ended())?;
            answer
        };
        let answer = answer.recv().map_err(|_| ended())??;
        if answer.is_none() {
            // The thread ends once nothing can send it a job.
            if let Some(Running { jobs, thread, .. }) = lock(&self.running).take() {
                drop(jobs);
                let _ = thread.join();
            }
        }
        Ok(answer.unwrap_or_default())
    }
}

/// The answer to a job about inputs that the program built; `close` has
/// none.
fn guest(session: &mut dyn Session, job: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut r = Reader::new(job);
    let mut out = Writer::default();
    match r.str() {
        "run" => {
            let live = numbers(&mut r).pop();
            let sources: Vec<(u32, &str)> = (0..r.count()).map(|_| (r.u32(), r.str())).collect();
            let native = asked::build::image(&mut r)?;
            asked::whole(&r)?;
            run(session, Image::Native(&native), &sources, live, &mut out);
        }
        "clear" => {
            asked::whole(&r)?;
            session.clear()?;
            put_state(session, &mut out);
        }
        "close" => return asked::whole(&r).map(|()| None),
        kind => return Err(format!("a session has no guest's job `{kind}`")),
    }
    Ok(Some(out.bytes))
}

const ON_NODE: &str = "internal: the session runs on Node";

/// Replays `sources` in `module`, the program of the last input, and then runs
/// input `live`; into `out` what it did, and the state of the record.
fn run(
    session: &mut dyn Session,
    module: Image<'_>,
    sources: &[(u32, &str)],
    live: Option<u32>,
    out: &mut Writer,
) {
    match session.run(module, sources, live) {
        Ok(ran) => {
            out.u8(1);
            put_ran(out, ran);
        }
        Err(why) => {
            out.u8(0);
            out.str(&why);
        }
    }
    put_state(session, out);
    // The input's output that ends without a line ending shows before the next
    // prompt.
    let _ = std::io::stdout().flush();
}

/// Whether the record of host calls has room, and whether it became full since
/// this was asked last.
fn put_state(session: &mut dyn Session, out: &mut Writer) {
    out.u8(session.recording().into());
    out.u8(session.take_journal_notice().into());
}

fn numbers(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

/// What a run did, as `read_ran` of `session.hd` reads it.
fn put_ran(out: &mut Writer, ran: hd_host::Ran) {
    out.u32(u32::try_from(ran.kept.len()).unwrap_or(u32::MAX));
    for list in [&ran.skipped, &ran.dropped] {
        out.len_of(list);
        for n in list {
            out.u32(*n);
        }
    }
    out.str(ran.reason.as_deref().unwrap_or_default());
    let Some((outcome, end)) = ran.live else {
        return out.u8(0);
    };
    out.u8(match end {
        End::Exit(0) => 1,
        End::Exit(_) | End::Trapped | End::Failed => 2,
        End::Stopped => 3,
        End::Cancelled => 4,
    });
    out.str(match &outcome {
        RunEnd::Internal(why) => why,
        _ => "",
    });
}

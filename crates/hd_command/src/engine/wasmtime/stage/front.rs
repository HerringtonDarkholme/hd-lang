//! The compiler's side of the front stage (#3389,
//! `crates/hd_resolve/DESIGN.md` §4.13): the native provider of the
//! stage's host trait, and the instance that takes one run's jobs
//! (`hd_driver::selfhost::Front`). The check stage takes its unit the same
//! way, an instance per unit.
//!
//! Beside the column methods, the stage calls two methods of the trait:
//!
//! ```text
//! ask(&mut self, request: &List[u8]) -> usize
//! answer(&mut self, into: &mut List[u8]) -> void
//! ```
//!
//! `ask` lends a request and returns its answer's length; the stage makes
//! a list of that length, and `answer` fills it. Two calls, since a
//! provider cannot allocate in the guest: Wasmtime's component ABI calls
//! back into the guest's `cabi_realloc` for the same reason.
//!
//! The request `next` ends the job before it and asks for another, which
//! is its answer; an empty one ends the stage. So the instance waits
//! inside a host call between jobs, and its trees and interfaces stay on
//! its heap: a language server's main loop, with the driver as the client.
//!
//! The provider lives on the instance's thread and the driver's answers
//! read a run borrowed on the caller's, so each request crosses to the
//! caller, which waits for the job anyway, and its answer crosses back.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use hd_driver::selfhost::{Front, Given};
use hd_run_wasmtime::native::{Answer, Borrowed, Dispatched, Failure, Handles, HostError, wire};
use hd_syntax::columns::Column;

use super::{Op, Ops, column_tag, copied};

/// What the caller sends the instance's thread.
type Job = (Vec<u8>, Given);

/// What the instance's thread sends the caller while a job runs.
enum Event {
    Ask(String),
    /// The job ended: its columns, or why one of them was refused.
    Done(Result<Given, String>),
}

/// The provider of one instance.
struct FrontCall {
    ops: Arc<Ops>,
    jobs: Receiver<Job>,
    events: Sender<Event>,
    answers: Receiver<Vec<u8>>,
    /// The last request's answer, until `answer` takes it.
    held: Vec<u8>,
    /// The running job's columns.
    given: Option<Result<Given, String>>,
}

impl FrontCall {
    /// The answer to `request`. cost: the driver's answer, and two thread
    /// handoffs.
    fn ask(&mut self, request: &str) -> Result<Vec<u8>, String> {
        // The caller takes a job's end before it drops the instance, so
        // only an instance with no job finds it gone.
        let gone = || "the compiler stopped answering".to_owned();
        if request != "next" {
            let event = Event::Ask(request.to_owned());
            self.events.send(event).map_err(|_| gone())?;
            return self.answers.recv().map_err(|_| gone());
        }
        if let Some(given) = self.given.take() {
            self.events.send(Event::Done(given)).map_err(|_| gone())?;
        }
        Ok(self.jobs.recv().map_or_else(
            |_| Vec::new(),
            |(job, given)| {
                self.given = Some(Ok(given));
                job
            },
        ))
    }

    /// Takes column `tag` of the running job.
    fn give(&mut self, d: &mut wire::Decoder<'_>, column: Column<'_>) -> Result<(), HostError> {
        let Some(Ok(given)) = &mut self.given else {
            // After a refused column, the rest say nothing.
            let _: u32 = d.unsigned()?;
            return Ok(());
        };
        let put = match given {
            Given::Syntax(columns) => {
                let tag = column_tag(d)?;
                columns.put(tag, column).map_err(|e| e.0)
            }
            Given::Unit(columns) => {
                let tag: u32 = d.unsigned()?;
                let slot = (tag as usize)
                    .checked_sub(1)
                    .and_then(|k| columns.get_mut(k));
                match (slot, column) {
                    (Some(slot), Column::Bytes(bytes)) => {
                        *slot = Some(bytes.to_vec());
                        Ok(())
                    }
                    _ => Err(format!(
                        "the stage gave column tag {tag}, which is no column of a unit"
                    )),
                }
            }
        };
        match put {
            Ok(()) => copied(column.bytes()),
            Err(why) => self.given = Some(Err(why)),
        }
        Ok(())
    }

    /// Serves method `method` of the stage trait. cost: one copy of the
    /// list the call lends, and the driver's answer to a request.
    fn serve(&mut self, method: usize, args: &[u8], borrowed: &mut Borrowed<'_>) -> Dispatched {
        let Some(op) = self.ops.op(method) else {
            return Err(wire::unknown_method(method).into());
        };
        let threw = Failure::Threw;
        let refuse = |why: String| Failure::Threw(HostError(why));
        let d = &mut wire::Decoder::new(args);
        let mut reply = Vec::new();
        match op {
            Op::Ask => {
                let request = std::str::from_utf8(borrowed.slice::<u8>(0).map_err(threw)?)
                    .map_err(|e| refuse(format!("the stage's request is not UTF-8: {e}")))?;
                copied(request.len());
                self.held = self.ask(request).map_err(refuse)?;
                let mut handles = Handles::default();
                let mut e = wire::Encoder::new(&mut handles);
                e.unsigned(self.held.len() as u64);
                reply = e.into_bytes();
            }
            Op::Answer => {
                let into = borrowed.slice_mut::<u8>(0).map_err(threw)?;
                if into.len() != self.held.len() {
                    return Err(refuse(format!(
                        "the stage's list holds {} bytes; the answer has {}",
                        into.len(),
                        self.held.len()
                    )));
                }
                into.copy_from_slice(&self.held);
                copied(into.len());
                self.held = Vec::new();
            }
            Op::Bytes => {
                let column = Column::Bytes(borrowed.slice::<u8>(0).map_err(threw)?);
                self.give(d, column).map_err(threw)?;
            }
            Op::Halves => {
                let column = Column::Halves(borrowed.slice::<u16>(0).map_err(threw)?);
                self.give(d, column).map_err(threw)?;
            }
            Op::Words => {
                let column = Column::Words(borrowed.slice::<u32>(0).map_err(threw)?);
                self.give(d, column).map_err(threw)?;
            }
            Op::SourceLen | Op::Source => return Err(wire::unknown_method(method).into()),
        }
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(reply))
    }
}

/// The dispatch of the stage trait: [`FrontCall::serve`].
fn dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    wire::provider::<FrontCall>(provider)?.serve(method, args, borrowed)
}

/// A loaded stage that takes jobs, the front stage or the check stage,
/// and the ops of its trait.
pub(crate) struct FrontStage {
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl FrontStage {
    pub(crate) fn new(name: &str, stage: hd_run_wasmtime::Stage) -> Result<FrontStage, String> {
        let ops = Arc::new(Ops::of(name, stage.contract(), &[])?);
        Ok(FrontStage { stage, ops })
    }

    /// Starts an instance whose first job is `settings`, which gives
    /// nothing.
    pub(crate) fn start_with(&self, settings: Vec<u8>) -> Result<Running, String> {
        let mut running = self.start()?;
        let none = Given::Unit(Box::default());
        running.run(settings, none, &mut |_| Vec::new())?;
        Ok(running)
    }

    /// Starts an instance, which waits for its first job.
    pub(crate) fn start(&self) -> Result<Running, String> {
        let (jobs, next) = channel::<Job>();
        let (events, happened) = channel::<Event>();
        let (answers, answered) = channel::<Vec<u8>>();
        let call = FrontCall {
            ops: Arc::clone(&self.ops),
            jobs: next,
            events,
            answers: answered,
            held: Vec::new(),
            given: None,
        };
        let ops = Arc::clone(&self.ops);
        let bind = Box::new(move || ops.bindings(Box::new(call), dispatch));
        Ok(Running {
            live: Some(Live {
                call: self.stage.start(bind)?,
                jobs,
                events: happened,
                answers,
            }),
            failed: String::new(),
        })
    }
}

/// An instance that takes jobs. Dropping it ends the instance, once the
/// stage's loop returns, and frees its heap.
pub(crate) struct Running {
    live: Option<Live>,
    /// Why there is no instance: what ended it.
    failed: String,
}

struct Live {
    call: hd_run_wasmtime::StageCall,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    answers: Sender<Vec<u8>>,
}

impl Running {
    /// Ends the instance: with no sender left, `next` answers with no job.
    fn end(&mut self) -> Result<(), String> {
        let Some(live) = self.live.take() else {
            return Ok(());
        };
        drop((live.jobs, live.answers, live.events));
        live.call.finish().map(|_| ())
    }
}

impl Front for Running {
    /// cost: the stage's work, one copy of the job, of each request and
    /// answer, and of each column, and two thread handoffs per request.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Given, String> {
        if let Some(live) = &self.live
            && live.jobs.send((job, given)).is_ok()
        {
            // Ends without `Done` when the instance's thread drops the
            // provider: the stage failed.
            while let Ok(event) = live.events.recv() {
                match event {
                    Event::Done(given) => return given,
                    Event::Ask(request) => {
                        if live.answers.send(serve(&request)).is_err() {
                            break;
                        }
                    }
                }
            }
        }
        if let Err(why) = self.end() {
            self.failed = why;
        } else if self.failed.is_empty() {
            "the stage ended before its jobs did".clone_into(&mut self.failed);
        }
        Err(self.failed.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The stage reported nothing after its last job, so there is no
        // run left to give an error to.
        let _ = self.end();
    }
}

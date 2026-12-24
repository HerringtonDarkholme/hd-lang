//! The compiler's side of a ported resolve or check stage (#3389, #3384,
//! `crates/hd_resolve/DESIGN.md` §4.13): the native provider of the
//! stage's host trait, and the call that runs the stage through it
//! (`hd_driver::selfhost::StageRunner::resolve` and `check`).
//!
//! Beside `bytes`, the stage calls two methods of the trait:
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
//! The provider lives on the call's thread and the driver's answers read
//! a run borrowed on the caller's, so each request crosses to the caller,
//! which waits for the stage anyway, and its answer crosses back.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hd_driver::selfhost::{UNIT_COLUMNS, UnitEntry};
use hd_host_abi::schema::Contract;
use hd_run_wasmtime::native::{Answer, Borrowed, Dispatched, Failure, Handles, HostError, wire};

use super::{Op, Ops, copied};

type Columns = [Option<Vec<u8>>; UNIT_COLUMNS];

/// One call of a unit stage: where its requests go, and what it
/// gives back.
struct UnitCall {
    ops: Arc<Ops>,
    requests: Sender<String>,
    answers: Receiver<Vec<u8>>,
    /// The last request's answer, until `answer` takes it.
    held: Vec<u8>,
    taken: Arc<Mutex<Columns>>,
}

impl UnitCall {
    /// Serves method `method` of the stage trait. cost: one copy of the
    /// list the call lends, and the driver's answer to a request.
    fn serve(&mut self, method: usize, args: &[u8], borrowed: &mut Borrowed<'_>) -> Dispatched {
        let Some(op) = self.ops.op(method) else {
            return Err(wire::unknown_method(method).into());
        };
        let threw = Failure::Threw;
        let refuse = |why: String| Failure::Threw(HostError(why));
        let d = &mut wire::Decoder::new(args);
        let reply = match op {
            Op::Ask => {
                let request = std::str::from_utf8(borrowed.slice::<u8>(0).map_err(threw)?)
                    .map_err(|e| refuse(format!("the stage's request is not UTF-8: {e}")))?;
                copied(request.len());
                let gone = |_| refuse("the compiler stopped answering".to_owned());
                self.requests
                    .send(request.to_owned())
                    .map_err(|e| gone(e.to_string()))?;
                self.held = self.answers.recv().map_err(|e| gone(e.to_string()))?;
                let mut handles = Handles::default();
                let mut e = wire::Encoder::new(&mut handles);
                e.unsigned(self.held.len() as u64);
                e.into_bytes()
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
                Vec::new()
            }
            Op::Bytes => {
                let column = borrowed.slice::<u8>(0).map_err(threw)?;
                let tag: u32 = d.unsigned().map_err(threw)?;
                let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
                let slot = (tag as usize)
                    .checked_sub(1)
                    .and_then(|k| taken.get_mut(k))
                    .ok_or_else(|| {
                        refuse(format!(
                            "the stage gave column tag {tag}, which is no column"
                        ))
                    })?;
                *slot = Some(column.to_vec());
                copied(column.len());
                Vec::new()
            }
            Op::SourceLen | Op::Source | Op::Halves | Op::Words => {
                return Err(wire::unknown_method(method).into());
            }
        };
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(reply))
    }
}

/// The dispatch of the stage trait: [`UnitCall::serve`].
fn dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    wire::provider::<UnitCall>(provider)?.serve(method, args, borrowed)
}

/// A loaded stage that reads a unit, and the ops of its trait.
pub(crate) struct UnitStage {
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl UnitStage {
    pub(crate) fn new(name: &str, stage: hd_run_wasmtime::Stage) -> Result<UnitStage, String> {
        let contract: Option<&Contract> = stage.contract();
        let ops = Arc::new(Ops::of(name, contract, &[])?);
        Ok(UnitStage { stage, ops })
    }

    /// One call: the entry of the unit `serve` answers about, or `None`
    /// when the stage gave no column.
    pub(crate) fn resolve(
        &self,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Option<UnitEntry>, String> {
        UnitEntry::of(self.call(serve)?)
    }

    /// One call: the bodies of the unit `serve` answers about, which the
    /// stage gives as column 1.
    pub(crate) fn check(&self, serve: &mut dyn FnMut(&str) -> Vec<u8>) -> Result<Vec<u8>, String> {
        let [bodies, ..] = self.call(serve)?;
        bodies.ok_or_else(|| "the stage gave no column 1".to_owned())
    }

    /// The columns one call gives. cost: the stage's run, one copy of
    /// each request, answer and column, and two thread handoffs a request.
    fn call(&self, serve: &mut dyn FnMut(&str) -> Vec<u8>) -> Result<Columns, String> {
        let (requests, asked) = channel::<String>();
        let (given, answers) = channel::<Vec<u8>>();
        let taken: Arc<Mutex<Columns>> = Arc::default();
        let call = UnitCall {
            ops: Arc::clone(&self.ops),
            requests,
            answers,
            held: Vec::new(),
            taken: Arc::clone(&taken),
        };
        let ops = Arc::clone(&self.ops);
        self.stage.call_while(
            Box::new(move || ops.bindings(Box::new(call), dispatch)),
            // Ends when the call drops its provider, and with it `requests`.
            || {
                for request in asked {
                    if given.send(serve(&request)).is_err() {
                        break;
                    }
                }
            },
        )?;
        let mut taken = taken.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(std::mem::take(&mut *taken))
    }
}

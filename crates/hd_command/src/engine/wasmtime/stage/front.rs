//! The compiler's side of the front stage (#3389,
//! `crates/hd_iface/DESIGN.md` §4.13): the native provider of the
//! stage's host trait, and the instance that takes one run's jobs
//! (`hd_driver::selfhost::Front`). The other programs that take jobs run
//! the same way.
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
//! The instance has a stack of its own on the thread that has the job
//! (`hd_run_wasmtime::Resident`), so what the job asks is answered in the
//! call that asks. rustc's queries and Swift's request evaluator answer a
//! compiler's own questions the same way, on the asker's thread.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_driver::selfhost::{Front, Given};
use hd_run_wasmtime::native::{Answer, Borrowed, Dispatched, Failure, Handles, HostError, wire};
use hd_syntax::columns::Column;

use super::{Op, Ops};
use hd_stages::columns::{copied, put};

/// How the thread that runs a job answers what the job asks.
type Serve = dyn FnMut(&[u8]) -> Vec<u8>;

/// The running job's [`Serve`], borrowed for the job ([`Running::run`]).
struct Lent(*mut Serve);

// SAFETY: only the job that lent it uses it, on its thread, and it is taken
// back before that job's call returns.
#[allow(unsafe_code)]
unsafe impl Send for Lent {}

/// What an instance's provider and its [`Running`] share.
#[derive(Default)]
struct State {
    /// The job the instance has not taken yet; an empty one ends it.
    next: Option<Vec<u8>>,
    serve: Option<Lent>,
    /// The last request's answer, until `answer` takes it.
    held: Vec<u8>,
    /// The running job's columns, or why one was refused.
    given: Option<Result<Given, String>>,
}

/// The provider of one instance. Whoever resumes the instance holds the
/// other end and runs it, so the lock is never waited for.
struct FrontCall {
    ops: Arc<Ops>,
    state: Arc<Mutex<State>>,
}

fn locked(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    /// The answer to `request`, or none for `next` while there is no job.
    fn ask(&mut self, request: &[u8]) -> Result<Option<Vec<u8>>, String> {
        if request == b"next" {
            return Ok(self.next.take());
        }
        let Some(Lent(serve)) = &self.serve else {
            return Err("the stage asked with no job".to_owned());
        };
        // SAFETY: `Running::run`, lower on this thread's stacks, lent it and
        // waits for this call; the state's lock leaves this its only use.
        #[allow(unsafe_code)]
        Ok(Some(unsafe { (**serve)(request) }))
    }

    /// Fills `into` with the held answer. cost: one copy.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        if into.len() != self.held.len() {
            return Err(format!(
                "the stage's list holds {} bytes; the answer has {}",
                into.len(),
                self.held.len()
            ));
        }
        into.copy_from_slice(&self.held);
        copied(into.len());
        self.held = Vec::new();
        Ok(())
    }

    /// Takes column `tag` of the running job. cost: one copy.
    fn give(&mut self, tag: u32, column: Column<'_>) {
        // After a refused column, the rest say nothing.
        if let Some(Ok(given)) = &mut self.given
            && let Err(why) = put(given, tag, column)
        {
            self.given = Some(Err(why));
        }
    }

    /// Serves method `method` of the stage trait. cost: one copy of the
    /// list the call lends, and the driver's answer to a request.
    fn serve(
        &mut self,
        ops: &Ops,
        method: usize,
        args: &[u8],
        borrowed: &mut Borrowed<'_>,
    ) -> Dispatched {
        let Some(op) = ops.op(method) else {
            return Err(wire::unknown_method(method).into());
        };
        let threw = Failure::Threw;
        let refuse = |why: String| Failure::Threw(HostError(why));
        let d = &mut wire::Decoder::new(args);
        let mut reply = Vec::new();
        match op {
            Op::Ask => {
                let request = borrowed.slice::<u8>(0).map_err(threw)?;
                let Some(answer) = self.ask(request).map_err(refuse)? else {
                    return Ok(Answer::Later);
                };
                copied(request.len());
                self.held = answer;
                let mut handles = Handles::default();
                let mut e = wire::Encoder::new(&mut handles);
                e.unsigned(self.held.len() as u64);
                reply = e.into_bytes();
            }
            Op::Answer => {
                let into = borrowed.slice_mut::<u8>(0).map_err(threw)?;
                self.answer(into).map_err(refuse)?;
            }
            Op::Bytes => {
                let column = Column::Bytes(borrowed.slice::<u8>(0).map_err(threw)?);
                self.give(d.unsigned().map_err(threw)?, column);
            }
            Op::Halves => {
                let column = Column::Halves(borrowed.slice::<u16>(0).map_err(threw)?);
                self.give(d.unsigned().map_err(threw)?, column);
            }
            Op::Words => {
                let column = Column::Words(borrowed.slice::<u32>(0).map_err(threw)?);
                self.give(d.unsigned().map_err(threw)?, column);
            }
        }
        d.finish().map_err(threw)?;
        Ok(Answer::Ready(reply))
    }
}

/// The dispatch of the stage trait: [`State::serve`].
fn dispatch(
    provider: &mut dyn std::any::Any,
    method: usize,
    args: &[u8],
    borrowed: &mut Borrowed<'_>,
    _: &mut Handles,
) -> Dispatched {
    let call = wire::provider::<FrontCall>(provider)?;
    locked(&call.state).serve(&call.ops, method, args, borrowed)
}

/// The host of an instance that this `hd` has as machine code.
#[cfg(feature = "dist")]
struct NativeCall(Arc<Mutex<State>>);

#[cfg(feature = "dist")]
impl hd_native::Host for NativeCall {
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String> {
        let mut state = locked(&self.0);
        let Some(answer) = state.ask(request)? else {
            return Ok(None);
        };
        state.held = answer;
        Ok(Some(state.held.len()))
    }

    fn answer(&mut self, into: &mut [u8]) -> Result<(), String> {
        locked(&self.0).answer(into)
    }

    fn give(&mut self, tag: u32, column: Column<'_>) -> Result<(), String> {
        locked(&self.0).give(tag, column);
        Ok(())
    }
}

/// Starts an instance of `program` that this `hd` has as machine code, or none
/// when it runs the program's module: a build without it, and a work report,
/// which counts the instructions that the module runs.
#[cfg_attr(not(feature = "dist"), expect(unused_variables))]
pub(crate) fn native(program: hd_stages::Program) -> Option<Result<Running, String>> {
    #[cfg(feature = "dist")]
    if !hd_base::work::on() {
        let state = Arc::default();
        let host = Box::new(NativeCall(Arc::clone(&state)));
        let instance = hd_native::Instance::new(program, host)?.map(Instance::Native);
        return Some(instance.and_then(|instance| Running::new(instance, state)));
    }
    None
}

/// A loaded stage that takes jobs, and the ops of its trait.
pub(crate) struct FrontStage {
    stage: hd_run_wasmtime::Stage,
    ops: Arc<Ops>,
}

impl FrontStage {
    pub(crate) fn new(name: &str, stage: hd_run_wasmtime::Stage) -> Result<FrontStage, String> {
        let ops = Arc::new(Ops::of(name, stage.contract())?);
        Ok(FrontStage { stage, ops })
    }

    /// Starts an instance, which waits for its first job.
    pub(crate) fn start(&self) -> Result<Running, String> {
        let state = Arc::default();
        let call = FrontCall {
            ops: Arc::clone(&self.ops),
            state: Arc::clone(&state),
        };
        let instance = self.stage.start(self.ops.bindings(call, dispatch))?;
        Running::new(Instance::Wasm(instance), state)
    }
}

const ENDED: &str = "the stage ended before its jobs did";

/// One run of a stage's `main`.
enum Instance {
    Wasm(hd_run_wasmtime::Resident),
    #[cfg(feature = "dist")]
    Native(hd_native::Instance),
}

impl Instance {
    fn resume(&mut self) -> Result<bool, String> {
        match self {
            Instance::Wasm(instance) => instance.resume(),
            #[cfg(feature = "dist")]
            Instance::Native(instance) => instance.resume(),
        }
    }
}

/// An instance that takes jobs. Dropping it ends the instance and frees its
/// heap.
pub(crate) struct Running {
    /// Gone once the stage ended or failed.
    instance: Option<Instance>,
    state: Arc<Mutex<State>>,
    /// Why there is no instance: what ended it.
    failed: String,
}

impl Running {
    /// The instance once it has done a first job, `settings`, which gives
    /// nothing.
    pub(crate) fn set(mut self, settings: Vec<u8>) -> Result<Running, String> {
        let none = Given::Unit(Box::default());
        self.run(settings, none, &mut |_| Vec::new())?;
        Ok(self)
    }

    /// `instance`, once it waits for its first job.
    fn new(mut instance: Instance, state: Arc<Mutex<State>>) -> Result<Running, String> {
        if !instance.resume()? {
            return Err(ENDED.to_owned());
        }
        Ok(Running {
            instance: Some(instance),
            state,
            failed: String::new(),
        })
    }
}

impl Front for Running {
    /// cost: the stage's work, and one copy of the job, of each request and
    /// answer, and of each column.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        // Out of its place while it runs, so one that panics is gone.
        let Some(mut instance) = self.instance.take() else {
            return Err(self.failed.clone());
        };
        // SAFETY: only the lifetime changes. The instance alone uses it,
        // which runs in `resume` below, and it is taken back after; a panic
        // through here drops the instance.
        #[allow(unsafe_code)]
        let lent = Lent(unsafe {
            std::mem::transmute::<&mut (dyn FnMut(&[u8]) -> Vec<u8> + '_), &mut Serve>(serve)
        });
        {
            let mut state = locked(&self.state);
            state.next = Some(job);
            state.given = Some(Ok(given));
            state.serve = Some(lent);
        }
        let ran = instance.resume();
        let given = {
            let mut state = locked(&self.state);
            state.serve = None;
            state.given.take()
        };
        self.failed = match (ran, given) {
            (Ok(true), Some(given)) => {
                self.instance = Some(instance);
                return given;
            }
            (Err(why), _) => why,
            _ => ENDED.to_owned(),
        };
        Err(self.failed.clone())
    }
}

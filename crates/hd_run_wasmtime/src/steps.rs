//! A durable run's step instances (`cli.durable.step`): `hd:rt` `step`
//! starts an OS thread with a new instance of the program's module, whose
//! host is the run's (`Host::step_host`). The instance runs `hd.init`,
//! then `hd.step` (`std.remote.step_serve`), whose `WorkerPort.next`
//! gives the one frame. The caller's wait is offloaded to the `hd-io`
//! runtime, so the rest of the program goes on meanwhile; `.finish` gives
//! the value the step's `Reply.Ran` holds, raises the step's panic, or
//! stops the run with a host failure.
//!
//! Each step has its own instance, reactor and thread, as Temporal's
//! activities and Cloudflare's steps run apart from their workflow: the
//! instance starts from the program's initial globals, and the workers it
//! starts end with it. A cancelled wait leaves the step's thread to run to
//! its end; its answer finds no receiver. Cost: one thread and one
//! instance per step; one copy of the frame in, one of the result out.

use std::sync::{Arc, mpsc};

use tokio::sync::oneshot;
use wasmtime::{Caller, Val};

use crate::abi::CrossError;
use crate::codec::{Dec, Wire};
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, Ret, Stop, bytes, int_arg};
use crate::runtime::reactor::Done;

/// How a step instance ended: the encoded value of its `Reply.Ran`, or
/// why it has none.
pub type Stepped = Result<Vec<u8>, Ended>;

/// A step instance that gave no value.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// It panicked, and wrote this report, after its `panic: `; its Wasm
    /// frames, innermost first.
    Panic(String, Vec<(u32, u32)>),
    /// It could not start, refused its frame, or gave no reply that
    /// decodes: a host failure (`cli.durable.step.failure`).
    Failed(String),
}

/// `hd:rt` `step.start` or `step.finish`.
pub(crate) fn call(
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::Step(Ok(value)) => Ok(Ret::value(&value)),
            Done::Step(Err(Ended::Panic(report, frames))) => Err(Stop::Step(report, frames).into()),
            Done::Step(Err(Ended::Failed(why))) => {
                Err(Stop::Internal(format!("a step instance {why}")).into())
            }
            _ => Err(not_completed()),
        };
    }
    let encoded = bytes(caller, int_arg(params, 0)?)?;
    let frame = Dec::new(&encoded).bytes()?.to_vec();
    let host = caller.data_mut();
    let Some(spawn) = host.workers.spawn.as_ref() else {
        return Err(Stop::Internal("a step instance has no module to start from".into()).into());
    };
    let (done, ended) = oneshot::channel();
    start(spawn, host.step_host(), frame, done)
        .map_err(|e| Stop::Internal(format!("a step instance's thread cannot start: {e}")))?;
    let wait = async move {
        Done::Step(
            ended
                .await
                .unwrap_or_else(|_| Err(Ended::Failed("ended without an answer".into()))),
        )
    };
    let h = host.reactor.offload(wait).map_err(Stop::Internal)?;
    Ok(Ret::pair(1, h))
}

/// Starts the thread of a step instance of `spawn`'s module on `host`,
/// which answers `done` once the instance ends.
fn start(
    spawn: &crate::workers::Spawn,
    host: crate::host::StepHost,
    frame: Vec<u8>,
    done: oneshot::Sender<Stepped>,
) -> std::io::Result<()> {
    let engine = crate::engine::WasmtimeEngine {
        config: spawn.config,
        engine: Arc::clone(&spawn.engine),
        profile: spawn.profile,
    };
    let module = crate::engine::Module(Arc::clone(&spawn.module), None, spawn.package.clone());
    // The one frame `next` gives; after it, `next` gives `.None`.
    let (frames, port) = mpsc::channel();
    let (reply, replied) = oneshot::channel();
    // ruled out: `port` is alive until the thread takes it.
    let _ = frames.send((frame, reply));
    std::thread::Builder::new()
        .name("hd-step".into())
        .stack_size(crate::engine::thread_stack(&spawn.config))
        // cost: one OS thread per step a durable run starts
        .spawn(move || {
            let mut host = host.host();
            host.workers.port = Some((port, None));
            let stepped = match engine.instantiate_step(&module, host) {
                Ok(mut inst) => run(&mut inst, replied),
                Err(e) => Err(Ended::Failed(format!("cannot start: {e:?}"))),
            };
            // ruled out: a caller that stopped waiting drops the answer.
            let _ = done.send(stepped);
        })
        .map(drop)
}

/// Runs the step instance `inst` to its end, and what it gave.
fn run(
    inst: &mut crate::instance::WasmtimeInstance,
    mut replied: oneshot::Receiver<Vec<u8>>,
) -> Stepped {
    use hd_run::{Instance as _, Outcome};
    let outcome = match inst.init() {
        Outcome::Exit(0) => hd_run::drive(inst, usize::MAX),
        other => other,
    };
    let host = inst.store.data_mut();
    // The driver's own panic, a deadlock, has no report yet: the step
    // writes it, as the caller would.
    if let Outcome::Panic(p) = &outcome {
        host.flush();
        host.report_panic(&p.category, &p.message);
    }
    if let Some(report) = host.panic_report() {
        return Err(Ended::Panic(report.to_owned(), inst.last_frames.clone()));
    }
    match (outcome, replied.try_recv()) {
        (Outcome::Exit(0), Ok(reply)) => ran(&reply),
        (Outcome::Exit(0), Err(_)) => Err(Ended::Failed("ended without a reply".into())),
        (Outcome::Exit(status), _) => Err(Ended::Failed(format!("exited with status {status}"))),
        (Outcome::Internal(e), _) => Err(Ended::Failed(format!("failed: {e}"))),
        // ruled out: reported above.
        (Outcome::Panic(p), _) => Err(Ended::Panic(
            format!("{}: {}\n", p.category, p.message),
            Vec::new(),
        )),
    }
}

/// The value a step instance's encoded `Reply` holds: its `Ran`'s
/// payload, or the refusal.
pub fn ran(reply: &[u8]) -> Stepped {
    let mut input = Dec::new(reply);
    match decode_reply(&mut input) {
        Ok(stepped) if input.rest() == 0 => stepped,
        _ => Err(Ended::Failed("sent a reply that does not decode".into())),
    }
}

/// `Reply` of `lib/std/remote.hd`: `Ran(payload)` is tag 0,
/// `Refused(error)` tag 1.
fn decode_reply(input: &mut Dec<'_>) -> Result<Stepped, crate::codec::DecodeError> {
    Ok(match input.tag(2)? {
        0 => Ok(input.bytes()?.to_vec()),
        _ => Err(Ended::Failed(format!(
            "refused its frame: {:?}",
            CrossError::dec(input)?
        ))),
    })
}

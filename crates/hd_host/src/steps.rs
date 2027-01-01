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

use std::sync::mpsc;

use hd_engine::{Caller, Val};
use tokio::sync::oneshot;

use crate::abi::CrossError;
use crate::codec::{Dec, Wire};
use crate::host::boundary::with_engine;
use crate::host::offload::{finished, not_completed};
use crate::host::{Host, Ret, Stop, bytes, usize_arg};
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
) -> hd_engine::Result<Ret> {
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
    let encoded = bytes(caller, usize_arg(params, 0)?)?;
    let sent = Dec::new(&encoded).bytes()?.to_vec();
    // The step's name, then its frame (`std.remote.step_run`).
    let mut dec = Dec::new(&sent);
    dec.bytes()?;
    let frame = sent[sent.len() - dec.rest()..].to_vec();
    let host = caller.data_mut();
    // In a durable run, the step's key, which the step instance's frame
    // carries first, and the engine of its attempt.
    let step = match host.dispatching.take() {
        Some(ticket) => with_engine(host, |pipe| pipe.step(ticket))?.flatten(),
        None => None,
    };
    let mut framed = Vec::with_capacity(frame.len() + 16);
    let key = step.as_ref().map_or("", |(key, _)| key.as_str());
    hd_base::leb::put(&mut framed, key.len() as u64);
    framed.extend_from_slice(key.as_bytes());
    framed.extend(frame);
    let frame = framed;
    let mut step_host = host.step_host();
    step_host.step = step.map(|(_, engine)| engine);
    let (done, ended) = oneshot::channel();
    // A test case's steps under `hd test --durable` start from the case's
    // program (`cli.test.durable`); a durable run's from its module.
    #[cfg(feature = "compiler")]
    let source = match (&host.test_steps, &host.workers.spawn) {
        (Some(steps), _) => Source::Test(steps.clone()),
        (None, Some(spawn)) => Source::Run(spawn.instantiator()),
        (None, None) => {
            return Err(
                Stop::Internal("a step instance has no module to start from".into()).into(),
            );
        }
    };
    #[cfg(not(feature = "compiler"))]
    let source = match &host.workers.spawn {
        Some(spawn) => Source::Run(spawn.instantiator()),
        None => {
            return Err(
                Stop::Internal("a step instance has no module to start from".into()).into(),
            );
        }
    };
    let stack = source.stack();
    start(source, stack, step_host, frame, done)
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

/// What a step instance is made of.
enum Source {
    /// A durable run's module, which `hd.init`, then `hd.step` run.
    Run((crate::engine::NativeEngine, crate::engine::Module)),
    /// A test case's program under `hd test --durable`.
    #[cfg(feature = "compiler")]
    Test(crate::test_engine::TestSteps),
}

impl Source {
    fn stack(&self) -> usize {
        match self {
            Source::Run((engine, _)) => crate::engine::thread_stack(&engine.config),
            #[cfg(feature = "compiler")]
            Source::Test(steps) => crate::engine::thread_stack(&steps.prepared.engine.config),
        }
    }

    fn instantiate(&self, host: Host) -> Result<crate::instance::NativeInstance, String> {
        match self {
            Source::Run((engine, module)) => engine
                .instantiate_step(module, host)
                .map_err(|e| format!("{e:?}")),
            #[cfg(feature = "compiler")]
            Source::Test(steps) => steps.instantiate(host),
        }
    }
}

/// Starts the thread of a step instance of `source` on `host`, which
/// answers `done` once the instance ends.
fn start(
    source: Source,
    stack: usize,
    host: crate::host::StepHost,
    frame: Vec<u8>,
    done: oneshot::Sender<Stepped>,
) -> std::io::Result<()> {
    // The one frame `next` gives; after it, `next` gives `.None`.
    let (frames, port) = mpsc::channel();
    let (reply, replied) = oneshot::channel();
    // ruled out: `port` is alive until the thread takes it.
    let _ = frames.send((frame, reply));
    std::thread::Builder::new()
        .name("hd-step".into())
        .stack_size(stack)
        // cost: one OS thread per step a durable run starts
        .spawn(move || {
            let mut host = host.host();
            host.workers.port = Some((port, None));
            let stepped = match source.instantiate(host) {
                Ok(mut inst) => run(&mut inst, replied),
                Err(e) => Err(Ended::Failed(format!("cannot start: {e}"))),
            };
            // ruled out: a caller that stopped waiting drops the answer.
            let _ = done.send(stepped);
        })
        .map(drop)
}

/// Runs the step instance `inst` to its end, and what it gave.
fn run(
    inst: &mut crate::instance::NativeInstance,
    mut replied: oneshot::Receiver<Vec<u8>>,
) -> Stepped {
    use hd_run::{Instance as _, RunEnd};
    let outcome = match inst.init() {
        RunEnd::Exit(0) => hd_run::drive(inst, usize::MAX),
        other => other,
    };
    let host = inst.store.data_mut();
    outcome
        .report(|text| {
            host.flush();
            host.err(text);
        })
        .map_err(|e| Ended::Failed(format!("failed: {e}")))?;
    match (outcome, replied.try_recv()) {
        (RunEnd::Exit(0), Ok(reply)) => ran(&reply),
        (RunEnd::Exit(0), Err(_)) => Err(Ended::Failed("ended without a reply".into())),
        (
            RunEnd::Panic {
                category,
                message,
                frames,
                ..
            },
            _,
        ) => Err(Ended::Panic(format!("{category}: {message}\n"), frames)),
        (other, _) => Err(Ended::Failed(format!(
            "exited with status {}",
            other.status()
        ))),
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

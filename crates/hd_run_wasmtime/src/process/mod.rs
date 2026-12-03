//! `Process.run!`. An ordinary run starts a native child (`native.rs`); a
//! test case's run starts one of its package's executables as a child
//! instance (`test_child.rs`). Either `.start` checks the grant and the
//! arguments at once, and the child runs off the program thread, so
//! `.finish` takes its result from the reactor.

use wasmtime::{Caller, Val};

use crate::abi::{HostMethod, Id, ProcessError, ProcessOutput};
use crate::codec::{Dec, Wire};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes, int_arg};
use crate::runtime::reactor::Done;

pub(crate) mod environment;
pub(crate) mod lookup;
pub(crate) mod native;
pub(crate) mod spawned;
pub(crate) mod test_child;

/// `Process.run`'s `.start`, or its `.finish` when `finish`.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    if method.id == Id::ProcessId {
        // cost: one current-process query, with no command/child allocation.
        return Ok(Ret::int(i64::from(std::process::id())));
    }
    if method.id == Id::ProcessWhich {
        return lookup::call(finish, caller, params);
    }
    if !matches!(
        method.id,
        Id::ProcessRun | Id::ProcessStatus | Id::ProcessOutputBytes
    ) {
        if method.id == Id::ProcessSpawn {
            return spawned::start(finish, caller, params);
        }
        return spawned::call(method.id, finish, caller, params);
    }
    let inherit = method.id == Id::ProcessStatus;
    let capture_bytes = method.id == Id::ProcessOutputBytes;
    if finish {
        return Ok(match finished(caller, params)? {
            Done::Process(ran) => Ret::encoded(if capture_bytes {
                native::finish_bytes(ran)
            } else {
                native::finish(ran)
            }),
            // A test child that ran into the time limit ends the case.
            Done::Child(None) => return Err(Stop::TimeLimit.into()),
            Done::Child(Some(encoded)) if inherit => {
                let output = Result::<ProcessOutput, ProcessError>::dec(&mut Dec::new(
                    &encoded.into_bytes(),
                ))?;
                Ret::value(&output.map(|output| output.status))
            }
            Done::Child(Some(encoded)) => Ret::encoded(encoded),
            _ => return Err(not_completed()),
        });
    }
    let b = bytes(caller, int_arg(params, 0)?)?;
    let host = caller.data_mut();
    match &host.environment {
        Some(environment) if host.testing.is_some() => {
            match test_child::start(
                &b,
                &host.grants,
                environment,
                &host.env_overlay,
                host.deadline(),
                inherit,
            )? {
                test_child::Start::Ready(e) => Ret::ready(e),
                test_child::Start::Run(run) => {
                    if capture_bytes {
                        pending(host.reactor.offload(run.wait_bytes()), test_child::not_run)
                    } else {
                        pending(host.reactor.offload(run.wait()), test_child::not_run)
                    }
                }
                test_child::Start::Process(mut request) => {
                    request.inherit = inherit;
                    let name = request.name.clone();
                    pending(host.reactor.offload(request.run()), |error| {
                        native::not_run(&name, error)
                    })
                }
            }
        }
        environment => {
            let cwd = environment.as_ref().map(|e| e.cwd.as_path());
            match native::start(&b, &host.grants, cwd)? {
                native::Start::Refused(e) => Ret::ready(e),
                native::Start::Run(mut request) => {
                    request.inherit = inherit;
                    request.inherit_environment(&host.env_overlay);
                    let name = request.name.clone();
                    pending(host.reactor.offload(request.run()), |error| {
                        native::not_run(&name, error)
                    })
                }
            }
        }
    }
}

//! `Process.run!`. An ordinary run starts a native child (`native.rs`); a
//! test case's run starts one of its package's executables as a child
//! instance (`test_child.rs`). Either `.start` checks the grant and the
//! arguments at once, and the child runs off the program thread, so
//! `.finish` takes its result from the reactor.

use hd_engine::{Caller, Val};

use crate::abi::{HostMethod, Id, ProcessError, ProcessOutput};
use crate::codec::{Dec, Wire};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes};
use crate::runtime::reactor::Done;

pub(crate) mod environment;
pub(crate) mod lookup;
pub(crate) mod native;
#[cfg(unix)]
pub(crate) mod own;
pub(crate) mod routing;
pub(crate) mod spawned;
pub(crate) mod streams;
#[cfg(feature = "compiler")]
pub(crate) mod test_child;
#[cfg(not(feature = "compiler"))]
pub(crate) mod test_child {
    pub(crate) enum Found {
        Ready(crate::codec::Enc),
        Process(Box<super::native::Request>),
    }
}

/// `Process.run`'s `.start`, or its `.finish` when `finish`.
pub(crate) fn call(
    method: &'static HostMethod,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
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
    let b = bytes(caller, params, 0)?;
    let host = caller.data_mut();
    let call = crate::abi::Command::dec(&mut Dec::new(&b))?;
    #[cfg(feature = "compiler")]
    let found = match &host.environment {
        Some(environment) if host.testing.is_some() => {
            test_child::find(&b, &host.grants, environment, &host.env_overlay)?
        }
        environment => {
            let cwd = environment.as_ref().map(|e| e.cwd.as_path());
            match native::start(&b, &host.grants, cwd)? {
                native::Start::Refused(encoded) => test_child::Found::Ready(encoded),
                native::Start::Run(mut request) => {
                    request.inherit_environment(&host.env_overlay);
                    test_child::Found::Process(request)
                }
            }
        }
    };
    #[cfg(not(feature = "compiler"))]
    let found = match native::start(&b, &host.grants, None)? {
        native::Start::Refused(encoded) => test_child::Found::Ready(encoded),
        native::Start::Run(mut request) => {
            request.inherit_environment(&host.env_overlay);
            test_child::Found::Process(request)
        }
    };
    if let test_child::Found::Ready(encoded) = found {
        return Ret::ready(encoded);
    }
    let sources = match routing::Sources::claim(host, &call, false) {
        Ok(sources) => sources,
        Err(message) => return Ret::ready(native::failed(ProcessError::Other { message })),
    };
    match found {
        test_child::Found::Ready(_) => unreachable!("ruled out: returned the refusal above"),
        test_child::Found::Process(mut request) => {
            request.inherit = inherit;
            request.sources = Some(sources);
            let name = request.name.clone();
            pending(host.reactor.offload(request.run()), |error| {
                native::not_run(&name, error)
            })
        }
        #[cfg(feature = "compiler")]
        test_child::Found::Instance(mut named) => {
            let deadline = host.deadline();
            let work = async move {
                let prepared = match sources.prepare().await {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        return Done::Child(Some(native::failed(ProcessError::Other {
                            message: error.to_string(),
                        })));
                    }
                };
                named.route(prepared);
                match test_child::start_named(named, deadline, inherit) {
                    test_child::Start::Run(run) => {
                        if capture_bytes {
                            run.wait_bytes().await
                        } else {
                            run.wait().await
                        }
                    }
                    test_child::Start::Ready(encoded) => Done::Child(Some(encoded)),
                }
            };
            pending(host.reactor.offload(work), test_child::not_run)
        }
    }
}

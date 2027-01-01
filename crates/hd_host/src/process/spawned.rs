//! `Process.spawn!` and the `std.process.Child` it drives
//! (`std-process.spawn`, owner decision 1 of #2474). `.start` checks the
//! command as `run!` does and resolves OS names asynchronously before
//! `.finish` starts the child, in a process group
//! (a Job on Windows) of its own; the child lives in the instance's handle
//! registry under [`CHILD`], and each pipe the program takes under
//! [`STDIN`] or [`OUTPUT`], so every number is checked in O(1) and never
//! issued twice.
//!
//! `ChildProcess.release`, which `Child`'s drop calls, drops the entry:
//! the group is killed at once and reaped on the `hd-io` runtime
//! (`native::Group`'s drop), as tokio's `kill_on_drop` does. The registry
//! drops every entry when the instance ends, a panic included, so no
//! child outlives the program (`std-process.child.panic`). `wait` takes the
//! child and the pipes still attached into one task that drains them and
//! reaps it (`std-process.child.wait`).
//!
//! A pipe read or write is an operation the pipe owns in the reactor, so
//! closing the pipe or ending the instance completes it with `Closed`.
//! Cost: one host call per spawn, kill, release or take; one per pipe
//! chunk, with at most the chunk held; `wait` holds the untaken output.
//!
//! In a test case the package provider starts the named program
//! (`test_child::find`), as `run!` does: an OS child for a program of a
//! separate engine, otherwise a child instance (`test_child::spawn`) that
//! this `Child` drives through the same handles.

use std::sync::Arc;

use hd_engine::{Caller, Val};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::abi::{Command as Call, Id, IoError, ProcessError, Stdio as OutputDestination};
use crate::codec::{Dec, Enc, Handle, Wire, encode};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes, int_arg, usize_arg};
use crate::runtime::native_io::io_error;
use crate::runtime::reactor::{Done, Owner};

use super::native::{self, Group, Reader, Started, Writer};
#[cfg(not(feature = "compiler"))]
use super::test_child::Found;
#[cfg(feature = "compiler")]
use super::test_child::{self, Found, Running};

/// The handle registry interface of a spawned child.
pub(crate) const CHILD: u32 = u32::MAX - 2;
/// The interface of a child's standard input pipe.
pub(crate) const STDIN: u32 = u32::MAX - 3;
/// The interface of a child's standard output or error pipe.
pub(crate) const OUTPUT: u32 = u32::MAX - 4;

/// The most bytes one read of a pipe asks the OS for.
const CHUNK: usize = crate::runtime::native_io::CHUNK;

/// A spawned child until its release: what runs, and the pipes the
/// program has not taken.
struct Child {
    name: String,
    /// The OS process id; 0 for a child instance, which has none, and
    /// for a lost child.
    id: u32,
    /// `None` for a child a durable resume lost ([`lost_child`]): its
    /// process went with the run that started it. `wait` takes it with
    /// the entry, so no other entry lacks it.
    run: Option<Run>,
    stdin: Option<Writer>,
    stdout: Option<Reader>,
    stderr: Option<Reader>,
    /// The number of the taken input pipe, which `wait` closes.
    taken_stdin: Option<u32>,
}

/// What a child runs as: an OS process group, or a test case's named
/// program as a child instance.
enum Run {
    Process(Group),
    #[cfg(feature = "compiler")]
    Instance(Running),
}

/// A taken input pipe; `None` once closed. Shared with a pending write.
pub(super) struct Input(pub(super) Arc<Mutex<Option<Writer>>>);

/// A taken output pipe, shared with a pending read.
pub(super) struct Output(pub(super) Arc<Mutex<Option<Reader>>>);

/// A resolved request owns no child; cancellation can drop it freely.
pub struct Prepared {
    // Keep the start allocation out of Done/Work, including Windows' wider paths.
    found: Found,
    routed: std::io::Result<super::routing::Prepared>,
    modes: [native::Mode; 3],
    path: std::io::Result<Option<std::path::PathBuf>>,
}

/// Why no child may have the input of `call`, if that is so.
pub(super) fn refused_input(call: &Call) -> Option<&'static str> {
    match call.input {
        Some(OutputDestination::Append { .. }) => Some("standard input cannot append to a path"),
        Some(OutputDestination::Stdout) => Some("Stdio.Stdout is valid only for stderr"),
        _ => None,
    }
}

/// `spawn`'s `.start`: the child's handle, or why it did not start.
pub(crate) fn start(
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::ProcessPrepared(prepared) => register(caller.data_mut(), prepared),
            _ => Err(not_completed()),
        };
    }
    let b = bytes(caller, params, 0)?;
    let host = caller.data_mut();
    #[cfg(feature = "compiler")]
    let cwd = host.environment.as_ref().map(|e| e.cwd.clone());
    #[cfg(not(feature = "compiler"))]
    let cwd: Option<std::path::PathBuf> = None;
    let call = Call::dec(&mut Dec::new(&b))?;
    let refused = |error| Ret::ready(native::failed(error));
    // `run!`'s checks and refusals, in its order, by the same provider;
    // then `input` may not append, since an input is no destination.
    #[cfg(feature = "compiler")]
    let found = match &host.environment {
        Some(environment) if host.testing.is_some() => {
            test_child::find(&b, &host.grants, environment, &host.env_overlay)?
        }
        _ => match native::start(&b, &host.grants, cwd.as_deref())? {
            native::Start::Refused(encoded) => Found::Ready(encoded),
            native::Start::Run(mut request) => {
                request.inherit_environment(&host.env_overlay);
                Found::Process(request)
            }
        },
    };
    #[cfg(not(feature = "compiler"))]
    let found = match native::start(&b, &host.grants, cwd.as_deref())? {
        native::Start::Refused(encoded) => Found::Ready(encoded),
        native::Start::Run(mut request) => {
            request.inherit_environment(&host.env_overlay);
            Found::Process(request)
        }
    };
    if !matches!(found, Found::Ready(_))
        && let Some(message) = refused_input(&call)
    {
        return refused(ProcessError::Other {
            message: message.into(),
        });
    }
    let modes = [
        native::mode(call.input.as_ref()),
        native::mode(call.stdout.as_ref()),
        native::mode(call.stderr.as_ref()),
    ];
    if let Found::Ready(encoded) = found {
        return Ret::ready(encoded);
    }
    let sources = match super::routing::Sources::claim(host, &call, true) {
        Ok(sources) => sources,
        Err(message) => return refused(ProcessError::Other { message }),
    };
    let name = match &found {
        Found::Ready(_) => unreachable!("ruled out: returned the refusal above"),
        #[cfg(feature = "compiler")]
        Found::Instance(named) => named.name.clone(),
        Found::Process(request) => request.name.clone(),
    };
    pending(
        host.reactor.offload(async move {
            let path = match &found {
                Found::Process(request) => {
                    super::lookup::resolve(
                        request.program.clone(),
                        request.cwd.clone(),
                        request.env.clone(),
                        request.env_cleared,
                    )
                    .await
                }
                #[cfg(feature = "compiler")]
                Found::Instance(_) => Ok(None),
                Found::Ready(_) => Ok(None),
            };
            let routed = if path.is_ok() {
                sources.prepare().await
            } else {
                Ok(super::routing::Prepared::default())
            };
            Done::ProcessPrepared(Prepared {
                found,
                routed,
                modes,
                path,
            })
        }),
        |error| native::not_run(&name, error),
    )
}

fn register(host: &mut Host, prepared: Prepared) -> hd_engine::Result<Ret> {
    let Prepared {
        found,
        routed,
        modes,
        path,
    } = prepared;
    let routed = match routed {
        Ok(routed) => routed,
        Err(error) => {
            return Ok(Ret::encoded(native::failed(ProcessError::Other {
                message: error.to_string(),
            })));
        }
    };
    let mut request = match found {
        Found::Ready(encoded) => return Ok(Ret::encoded(encoded)),
        #[cfg(feature = "compiler")]
        Found::Instance(mut named) => {
            let name = named.name.clone();
            named.route(routed);
            let runtime = crate::runtime::io::handle().map_err(Stop::Internal)?;
            let started = {
                let _context = runtime.enter();
                // cost: one named test child per spawn call, nothing scanned.
                test_child::spawn(named, modes, host.deadline())
            };
            return match started {
                Ok(spawned) => Ok(Ret::encoded(insert(
                    host,
                    Child {
                        name,
                        id: 0,
                        run: Some(Run::Instance(spawned.running)),
                        stdin: spawned.stdin,
                        stdout: spawned.stdout,
                        stderr: spawned.stderr,
                        taken_stdin: None,
                    },
                ))),
                Err(encoded) => Ok(Ret::encoded(encoded)),
            };
        }
        Found::Process(mut request) => {
            request.routed = routed;
            request
        }
    };
    request.program = match path.and_then(|path| {
        path.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "program not found"))
    }) {
        Ok(path) => path.into_os_string(),
        Err(error) => return Ok(Ret::encoded(native::finish_error(request.name, error))),
    };
    let runtime = crate::runtime::io::handle().map_err(Stop::Internal)?;
    // cost: one process per call, started on the program thread at once.
    let started = {
        let _context = runtime.enter();
        native::spawn(&mut request, modes)
    };
    let Started {
        group,
        id,
        stdin,
        stdout,
        stderr,
    } = match started {
        Ok(started) => started,
        Err(error) => {
            return Ok(Ret::encoded(native::finish_error(request.name, error)));
        }
    };
    let child = Child {
        name: request.name,
        id,
        run: Some(Run::Process(group)),
        stdin: stdin.map(|pipe| Box::new(pipe) as Writer),
        stdout,
        stderr: stderr.map(|pipe| Box::new(pipe) as Reader),
        taken_stdin: None,
    };
    Ok(Ret::encoded(insert(host, child)))
}

/// The entry of a child a durable resume lost: `wait` and `try_wait`
/// fail, `kill` and `terminate` do nothing, and it has no pipes to take.
pub(crate) fn lost_child() -> Box<dyn std::any::Any> {
    Box::new(Child {
        name: String::new(),
        id: 0,
        run: None,
        stdin: None,
        stdout: None,
        stderr: None,
        taken_stdin: None,
    })
}

/// What `wait` and `try_wait` of a lost child fail with.
fn lost() -> ProcessError {
    ProcessError::Other {
        message: "the durable run stopped while the child ran; the child is lost".into(),
    }
}

/// Issues the handle of a started child.
fn insert(host: &mut Host, child: Child) -> Enc {
    match host.handles.insert_host(CHILD, Box::new(child)) {
        Ok(number) => encode(&Ok::<Handle, ProcessError>(Handle(u64::from(number)))),
        Err(error) => native::failed(ProcessError::Other { message: error.0 }),
    }
}

/// A `ChildProcess`, `ChildStdin` or `ChildOutput` call, or a wait's,
/// read's or write's `.finish`.
pub(crate) fn call(
    id: Id,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> hd_engine::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::Process(ran) => Ok(Ret::encoded(native::finish(ran))),
            Done::Read(read) => Ok(Ret::encoded(chunk(read))),
            Done::Fs(encoded) | Done::Child(Some(encoded)) => Ok(Ret::encoded(encoded)),
            // A child instance that ran into the time limit ends the case.
            Done::Child(None) => Err(Stop::TimeLimit.into()),
            _ => Err(not_completed()),
        };
    }
    let number = u32::try_from(int_arg(params, 0)?).unwrap_or(0);
    match id {
        Id::ProcessChildStdinHostHandle | Id::ProcessChildOutputHostHandle => {
            Ok(Ret::encoded(encode(&Some(u64::from(number)))))
        }
        Id::ProcessChildStdinWrite => {
            let encoded = bytes(caller, params, 1)?;
            let chunk = Vec::<u8>::dec(&mut Dec::new(&encoded))?;
            write(caller.data_mut(), number, chunk)
        }
        Id::ProcessChildStdinFlush => Ret::ready(
            match caller.data_mut().handles.host::<Input>(number, STDIN) {
                Some(_) => encode(&Ok::<(), IoError>(())),
                None => closed(),
            },
        ),
        Id::ProcessChildStdinClose => {
            close_input(caller.data_mut(), number);
            Ok(Ret::void())
        }
        Id::ProcessChildOutputRead => {
            let max = usize_arg(params, 1)?;
            read(caller.data_mut(), number, max)
        }
        _ => child(id, caller.data_mut(), number),
    }
}

/// A `ChildProcess` method.
fn child(id: Id, host: &mut Host, number: u32) -> hd_engine::Result<Ret> {
    if id == Id::ProcessChildProcessRelease {
        // A number that is not live was released: only unchecked code makes
        // one this instance never issued. Releasing it again does nothing.
        if host.handles.host::<Child>(number, CHILD).is_some() {
            host.handles
                .release(number, CHILD)
                .map_err(|error| Stop::Contract(error.0))?;
        }
        return Ok(Ret::void());
    }
    let Some(child) = host.handles.host::<Child>(number, CHILD) else {
        return Err(Stop::Contract("a call on a released child".into()).into());
    };
    match id {
        Id::ProcessChildProcessId => Ok(Ret::int(i64::from(child.id))),
        Id::ProcessChildProcessKill => {
            match &mut child.run {
                Some(Run::Process(group)) => group.kill(),
                #[cfg(feature = "compiler")]
                Some(Run::Instance(running)) => running.kill(),
                None => {}
            }
            Ok(Ret::void())
        }
        Id::ProcessChildProcessTerminate => {
            if let Some(run) = &mut child.run {
                match run {
                    Run::Process(group) => group.terminate(),
                    #[cfg(feature = "compiler")]
                    Run::Instance(running) => running.terminate(),
                }
            }
            Ok(Ret::void())
        }
        Id::ProcessChildProcessTakeStdin => {
            let pipe = child.stdin.take();
            let issued = issue(
                host,
                STDIN,
                pipe.map(|p| Box::new(Input(Arc::new(Mutex::new(Some(p)))))),
            );
            if let (Some(number_in), Some(child)) =
                (issued, host.handles.host::<Child>(number, CHILD))
            {
                child.taken_stdin = Some(number_in);
            }
            Ok(Ret::value(&issued.map(|n| Handle(u64::from(n)))))
        }
        Id::ProcessChildProcessTakeStdout => {
            let pipe = child
                .stdout
                .take()
                .map(|p| Box::new(Output(Arc::new(Mutex::new(Some(p))))));
            Ok(Ret::value(
                &issue(host, OUTPUT, pipe).map(|n| Handle(u64::from(n))),
            ))
        }
        Id::ProcessChildProcessTakeStderr => {
            let pipe = child
                .stderr
                .take()
                .map(|p| Box::new(Output(Arc::new(Mutex::new(Some(p))))));
            Ok(Ret::value(
                &issue(host, OUTPUT, pipe).map(|n| Handle(u64::from(n))),
            ))
        }
        Id::ProcessChildProcessTryWait => {
            let result = match &mut child.run {
                Some(Run::Process(group)) => group
                    .try_wait()
                    .map(|status| status.map(|(code, _)| code))
                    .map_err(|error| ProcessError::Other {
                        message: format!("try_wait: {error}"),
                    }),
                #[cfg(feature = "compiler")]
                Some(Run::Instance(running)) => running.try_wait()?,
                None => Err(lost()),
            };
            Ret::ready(encode(&result))
        }
        Id::ProcessChildProcessWait => {
            let Some(run) = child.run.take() else {
                host.handles
                    .release(number, CHILD)
                    .map_err(|error| Stop::Contract(error.0))?;
                return Ret::ready(native::failed(lost()));
            };
            // Closing the input lets a child that reads to its end exit.
            drop(child.stdin.take());
            let (name, stdout, stderr, taken) = (
                child.name.clone(),
                child.stdout.take(),
                child.stderr.take(),
                child.taken_stdin.take(),
            );
            if let Some(input) = taken {
                close_input(host, input);
            }
            // `wait` ends the handle: `Child` releases nothing after it
            // (`std-process.child.wait`).
            host.handles
                .release(number, CHILD)
                .map_err(|error| Stop::Contract(error.0))?;
            let not_run = |error: &str| native::not_run(&name, error);
            match run {
                Run::Process(group) => pending(
                    host.reactor
                        .offload(native::wait(name.clone(), group, stdout, stderr)),
                    not_run,
                ),
                #[cfg(feature = "compiler")]
                Run::Instance(running) => pending(
                    host.reactor
                        .offload(running.wait(name.clone(), stdout, stderr)),
                    not_run,
                ),
            }
        }
        _ => Err(not_completed()),
    }
}

/// Issues a pipe handle for `value`, if there is one.
fn issue<T: 'static>(host: &mut Host, interface: u32, value: Option<Box<T>>) -> Option<u32> {
    host.handles.insert_host(interface, value?).ok()
}

/// Closes the input pipe `number`: the child reads its end, and a write
/// still pending on it completes with `Closed`.
fn close_input(host: &mut Host, number: u32) {
    if host.handles.host::<Input>(number, STDIN).is_some() {
        host.reactor
            .dispose_owned(owner("ChildStdin", number), || Done::Fs(closed()));
        let _ = host.handles.release(number, STDIN);
    }
}

/// One `ChildStdin.write`: every byte of `chunk`, waiting while the child
/// leaves its pipe full.
fn write(host: &mut Host, number: u32, chunk: Vec<u8>) -> hd_engine::Result<Ret> {
    let Some(Input(pipe)) = host.handles.host::<Input>(number, STDIN) else {
        return Ret::ready(closed());
    };
    let pipe = Arc::clone(pipe);
    let work = async move {
        let mut guard = pipe.lock().await;
        let written = match guard.as_mut() {
            Some(stdin) => stdin.write_all(&chunk).await,
            None => return Done::Fs(closed()),
        };
        Done::Fs(encode(
            &written.map_err(|error| io_error(&error, format!("write: {error}"))),
        ))
    };
    pending(
        host.reactor
            .offload_for(Some(owner("ChildStdin", number)), work),
        |error| {
            encode(&Err::<(), _>(IoError::Other {
                message: error.to_owned(),
            }))
        },
    )
}

/// One `ChildOutput.read`: the bytes the pipe has, at most `max`, or none
/// at the child's end of output.
fn read(host: &mut Host, number: u32, max: usize) -> hd_engine::Result<Ret> {
    let Some(Output(pipe)) = host.handles.host::<Output>(number, OUTPUT) else {
        return Ret::ready(encode(&Err::<Vec<u8>, _>(IoError::Closed)));
    };
    if max == 0 {
        return Ret::ready(encode(&Ok::<Vec<u8>, IoError>(Vec::new())));
    }
    let pipe = Arc::clone(pipe);
    let work = async move {
        let mut bytes = vec![0; max.min(CHUNK)];
        let mut guard = pipe.lock().await;
        let Some(pipe) = guard.as_mut() else {
            return Done::Fs(closed());
        };
        let read = pipe.read(&mut bytes).await.map(|n| {
            bytes.truncate(n);
            bytes
        });
        Done::Read(read)
    };
    pending(
        host.reactor
            .offload_for(Some(owner("ChildOutput", number)), work),
        |error| {
            encode(&Err::<Vec<u8>, _>(IoError::Other {
                message: error.to_owned(),
            }))
        },
    )
}

pub(super) fn owner(kind: &'static str, number: u32) -> Owner {
    (kind, i64::from(number))
}

fn closed() -> Enc {
    encode(&Err::<(), _>(IoError::Closed))
}

/// `Result[List[u8], IoError]` of a pipe read.
fn chunk(read: std::io::Result<Vec<u8>>) -> Enc {
    encode(&read.map_err(|error| io_error(&error, format!("read: {error}"))))
}

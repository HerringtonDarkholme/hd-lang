//! `Process.spawn!` and the `std.process.Child` it drives
//! (`std-process.spawn`, owner decision 1 of #2474). `.start` checks the
//! command as `run!` does and starts the child at once, in a process group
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

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;
use wasmtime::{Caller, Val};

use crate::abi::{Command as Call, Id, IoError, ProcessError, Stdio as OutputDestination};
use crate::codec::{Dec, Enc, Handle, Wire, encode};
use crate::host::offload::{finished, not_completed, pending};
use crate::host::{Host, Ret, Stop, bytes, count_arg, int_arg};
use crate::runtime::reactor::{Done, Owner};

use super::native::{self, Group, Started};

/// The handle registry interface of a spawned child.
pub(crate) const CHILD: u32 = u32::MAX - 2;
/// The interface of a child's standard input pipe.
pub(crate) const STDIN: u32 = u32::MAX - 3;
/// The interface of a child's standard output or error pipe.
pub(crate) const OUTPUT: u32 = u32::MAX - 4;

/// The most bytes one read of a pipe asks the OS for.
const CHUNK: usize = crate::net::CHUNK;

/// A spawned child until its release: the group, and the pipes the
/// program has not taken.
struct Child {
    name: String,
    id: u32,
    group: Option<Group>,
    stdin: Option<tokio::process::ChildStdin>,
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<tokio::process::ChildStderr>,
    /// The number of the taken input pipe, which `wait` closes.
    taken_stdin: Option<u32>,
}

/// A taken input pipe; `None` once closed. Shared with a pending write.
struct Input(Arc<Mutex<Option<tokio::process::ChildStdin>>>);

/// A taken output pipe, shared with a pending read.
struct Output(Arc<Mutex<Box<dyn tokio::io::AsyncRead + Unpin + Send>>>);

/// A resolved request owns no child; cancellation can drop it freely.
pub struct Prepared {
    // Retain the start allocation so Done/Work do not embed a wide request.
    request: Box<native::Request>,
    modes: [native::Mode; 3],
    path: std::io::Result<Option<std::path::PathBuf>>,
}

/// `spawn`'s `.start`: the child's handle, or why it did not start.
pub(crate) fn start(
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::ProcessPrepared(prepared) => register(caller.data_mut(), prepared),
            _ => Err(not_completed()),
        };
    }
    let b = bytes(caller, int_arg(params, 0)?)?;
    let host = caller.data_mut();
    let cwd = host.environment.as_ref().map(|e| e.cwd.clone());
    let call = Call::dec(&mut Dec::new(&b))?;
    let refused = |error| Ret::ready(native::failed(error));
    // `run!`'s checks and refusals, in its order; then `input` may not
    // append, since an input is no destination.
    let request = match native::start(&b, &host.grants, cwd.as_deref())? {
        native::Start::Refused(encoded) => return Ret::ready(encoded),
        native::Start::Run(request) => request,
    };
    if matches!(call.input, Some(OutputDestination::Append { .. })) {
        return refused(ProcessError::Other {
            message: "standard input cannot append to a path".into(),
        });
    }
    let modes = [
        native::mode(call.input.as_ref()),
        native::mode(call.stdout.as_ref()),
        native::mode(call.stderr.as_ref()),
    ];
    let name = request.name.clone();
    pending(
        host.reactor.offload(async move {
            let path = super::lookup::resolve(
                request.program.clone(),
                request.cwd.clone(),
                request.env.clone(),
            )
            .await;
            Done::ProcessPrepared(Prepared {
                request,
                modes,
                path,
            })
        }),
        |error| native::not_run(&name, error),
    )
}

fn register(host: &mut Host, prepared: Prepared) -> wasmtime::Result<Ret> {
    let Prepared {
        mut request,
        modes,
        path,
    } = prepared;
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
        native::spawn(&request, modes)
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
        group: Some(group),
        stdin,
        stdout,
        stderr,
        taken_stdin: None,
    };
    match host.handles.insert_host(CHILD, Box::new(child)) {
        Ok(number) => Ok(Ret::encoded(encode(&Ok::<Handle, ProcessError>(Handle(
            u64::from(number),
        ))))),
        Err(error) => Ok(Ret::encoded(native::failed(ProcessError::Other {
            message: error.0,
        }))),
    }
}

/// A `ChildProcess`, `ChildStdin` or `ChildOutput` call, or a wait's,
/// read's or write's `.finish`.
pub(crate) fn call(
    id: Id,
    finish: bool,
    caller: &mut Caller<'_, Host>,
    params: &[Val],
) -> wasmtime::Result<Ret> {
    if finish {
        return match finished(caller, params)? {
            Done::Process(ran) => Ok(Ret::encoded(native::finish(ran))),
            Done::Read(read) => Ok(Ret::encoded(chunk(read))),
            Done::Fs(encoded) => Ok(Ret::encoded(encoded)),
            _ => Err(not_completed()),
        };
    }
    let number = u32::try_from(int_arg(params, 0)?).unwrap_or(0);
    match id {
        Id::ProcessChildStdinWrite => {
            let encoded = bytes(caller, int_arg(params, 1)?)?;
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
            let max = count_arg(params, 1)?;
            read(caller.data_mut(), number, max)
        }
        _ => child(id, caller.data_mut(), number),
    }
}

/// A `ChildProcess` method.
fn child(id: Id, host: &mut Host, number: u32) -> wasmtime::Result<Ret> {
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
            if let Some(group) = &mut child.group {
                group.kill();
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
                .map(|p| Box::new(Output(Arc::new(Mutex::new(Box::new(p))))));
            Ok(Ret::value(
                &issue(host, OUTPUT, pipe).map(|n| Handle(u64::from(n))),
            ))
        }
        Id::ProcessChildProcessTakeStderr => {
            let pipe = child
                .stderr
                .take()
                .map(|p| Box::new(Output(Arc::new(Mutex::new(Box::new(p))))));
            Ok(Ret::value(
                &issue(host, OUTPUT, pipe).map(|n| Handle(u64::from(n))),
            ))
        }
        Id::ProcessChildProcessWait => {
            let Some(group) = child.group.take() else {
                return Ret::ready(native::failed(ProcessError::Other {
                    message: "the child was already waited for".into(),
                }));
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
            pending(
                host.reactor
                    .offload(native::wait(name.clone(), group, stdout, stderr)),
                |error| native::not_run(&name, error),
            )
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
fn write(host: &mut Host, number: u32, chunk: Vec<u8>) -> wasmtime::Result<Ret> {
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
        Done::Fs(encode(&written.map_err(|error| IoError::Other {
            message: format!("write: {error}"),
        })))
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
fn read(host: &mut Host, number: u32, max: usize) -> wasmtime::Result<Ret> {
    let Some(Output(pipe)) = host.handles.host::<Output>(number, OUTPUT) else {
        return Ret::ready(encode(&Err::<Vec<u8>, _>(IoError::Closed)));
    };
    if max == 0 {
        return Ret::ready(encode(&Ok::<Vec<u8>, IoError>(Vec::new())));
    }
    let pipe = Arc::clone(pipe);
    let work = async move {
        let mut bytes = vec![0; max.min(CHUNK)];
        let read = pipe.lock().await.read(&mut bytes).await.map(|n| {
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

fn owner(kind: &'static str, number: u32) -> Owner {
    (kind, i64::from(number))
}

fn closed() -> Enc {
    encode(&Err::<(), _>(IoError::Closed))
}

/// `Result[List[u8], IoError]` of a pipe read.
fn chunk(read: std::io::Result<Vec<u8>>) -> Enc {
    encode(&read.map_err(|error| IoError::Other {
        message: format!("read: {error}"),
    }))
}

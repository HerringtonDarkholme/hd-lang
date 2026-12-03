//! A test case's named children (`cli.test.process`): `run!`, `status!`
//! and `spawn!` share [`find`], so each starts the same package programs
//! with the same refusals, and an unknown name never reaches the host
//! PATH. A program compiled for this engine runs as a child instance on a
//! thread of its own; one whose engine is another process starts as an
//! OS child, as `native.rs` starts any program.
//!
//! A spawned child instance has no OS process to signal: its kill cancels
//! the instance through its host's interrupt flag and closes its in-memory
//! pipes, so a write it blocks on fails and its standard input ends. Its
//! `wait!` then reports what the Node host reports for a killed child,
//! status 137 and signal 9 (`std-process.output.signal.windows`).

use std::future::{Future, poll_fn};
use std::io::{self, BufReader, Cursor, Read, Write};
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::task::Poll;
use std::time::Instant;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, oneshot};

use super::native::{
    self, Mode, Reader, Request, Writer, destinations, failed, resolve_dir, validate,
};
use crate::Shared;
use crate::abi::{Command, ProcessError, ProcessOutput, ProcessOutputBytes};
use crate::codec::{Dec, Enc, Wire, encode};
use crate::host::{Host, HostIo, Stop};
use crate::runtime::reactor::Done;
use crate::test_engine::TestEnvironment;
use crate::test_engine::engine::NamedCode;
use hd_run::stdio::Destination;
use hd_run::{Grants, Instance, Outcome};

/// `Process.run!` of a named test child: refused at once, or running.
pub enum Start {
    /// The grant, the name or the thread refused: the encoded result.
    Ready(Enc),
    /// The child runs on its own thread.
    Run(ChildRun),
    /// A named child whose selected engine runs in a separate process.
    #[cfg(feature = "testing")]
    Process(Box<Request>),
}

/// A named program the test provider accepted, before it starts.
pub(crate) enum Found {
    /// The grant, the name or the command refused: the encoded result.
    Ready(Enc),
    /// A program whose selected engine runs in a separate process.
    Process(Box<Request>),
    /// A program that runs as a child instance in this process.
    Instance(Box<Named>),
}

/// A child instance to start: its code, and its command as resolved.
pub(crate) struct Named {
    engine: Arc<crate::WasmtimeEngine>,
    module: Arc<crate::Module>,
    grants: Grants,
    /// The libraries of the child's C-bound root traits.
    c: Arc<[crate::native::c::Library]>,
    pub(crate) name: String,
    args: Vec<String>,
    input: Vec<u8>,
    input_file: Option<std::fs::File>,
    relays: super::streams::Relays,
    cwd: PathBuf,
    /// The effective child edits and inheritance flag, folded with the parent.
    env: super::environment::Environment,
    merge_stderr: bool,
    stdout: Option<Destination>,
    stderr: Option<Destination>,
}

/// How a child instance ended: its status and signal, the message of a
/// run that failed, or `None` when the deadline had passed (the
/// time-limit trap).
type Ended = Option<Result<(i32, Option<i32>), String>>;

/// The bytes an in-memory pipe holds before a write waits, as an OS pipe
/// holds on Linux and macOS: a child that writes more than the program
/// reads blocks, as an OS child does.
const PIPE: usize = 1 << 16;

/// A child instance running on its own big-stack thread. A child needs the
/// stack of a test engine's thread, which a tokio task does not have, so
/// the thread delivers how it ended to a task that waits for it. Dropping
/// it, as an abort drops that task, kills the child; its late result goes
/// nowhere.
pub(crate) struct Running {
    /// Set to interrupt the child: its host checks it at every host call,
    /// in its waits and at epoch ticks, so the thread ends promptly.
    stop: crate::HostInterrupt,
    #[cfg(unix)]
    signals: hd_run::signals::Domain,
    pipes: Arc<Pipes>,
    result: oneshot::Receiver<Ended>,
    completed: Option<Ended>,
    relays: super::streams::Relays,
}

/// A `run!` child instance: its thread, and the output it captures.
pub struct ChildRun {
    running: Running,
    name: String,
    out: Shared,
    err: Shared,
}

impl ChildRun {
    /// The task: waits for the child's result.
    pub async fn wait(self) -> Done {
        self.wait_as(false).await
    }

    pub async fn wait_bytes(self) -> Done {
        self.wait_as(true).await
    }

    async fn wait_as(mut self, capture_bytes: bool) -> Done {
        let ended = self.running.completion().await;
        output_as(
            ended,
            self.name,
            &self.out.take(),
            &self.err.take(),
            capture_bytes,
        )
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.running.stop.flag)
    }
}

/// The result for a child that could not run.
pub(crate) fn not_run(error: &str) -> Enc {
    failed(ProcessError::Other {
        message: format!("cannot run the test child: {error}"),
    })
}

/// The test provider's lookup: the grant and the name are checked, then
/// the command as `run!` checks it. An unknown name is `NotFound`.
pub(crate) fn find(
    bytes: &[u8],
    grants: &Grants,
    environment: &TestEnvironment,
    env_overlay: &super::environment::Environment,
) -> wasmtime::Result<Found> {
    let call = Command::dec(&mut Dec::new(bytes))?;
    if !grants.covers_name("Process", &call.program) {
        return Ok(Found::Ready(failed(ProcessError::NotGranted)));
    }
    let Some(child) = environment
        .children
        .iter()
        .find(|child| child.name == call.program)
    else {
        return Ok(Found::Ready(failed(ProcessError::NotFound {
            program: call.program,
        })));
    };
    if let Some(message) = validate(&call) {
        return Ok(Found::Ready(failed(ProcessError::Other { message })));
    }
    let cwd = match resolve_dir(&call, Some(&environment.cwd)) {
        Ok(dir) => dir.unwrap_or_else(|| environment.cwd.clone()),
        Err(message) => return Ok(Found::Ready(failed(ProcessError::Other { message }))),
    };
    let (stdout, stderr) = match destinations(&call, grants, Some(&environment.cwd)) {
        Ok(streams) => streams,
        Err(error) => return Ok(Found::Ready(failed(error))),
    };
    let merge_stderr = matches!(call.stderr, Some(crate::abi::Stdio::Stdout));
    let env = env_overlay.child(&call.env, call.env_cleared);
    let input = call.stdin_bytes.unwrap_or_else(|| call.stdin.into_bytes());
    let (name, args) = (call.program, call.args);
    Ok(match &child.code {
        NamedCode::Native {
            engine,
            module,
            grants,
            c,
        } => Found::Instance(Box::new(Named {
            engine: Arc::clone(engine),
            module: Arc::clone(module),
            grants: grants.clone(),
            c: Arc::clone(c),
            name,
            args,
            input,
            input_file: None,
            relays: super::streams::Relays::default(),
            cwd,
            env,
            merge_stderr,
            stdout,
            stderr,
        })),
        NamedCode::Command {
            program,
            args: prefix,
        } => {
            let mut arguments = prefix.clone();
            arguments.extend(args);
            Found::Process(Box::new(Request {
                sources: None,
                routed: super::routing::Prepared::default(),
                merge_stderr,
                stdout,
                stderr,
                inherit: false,
                name,
                program: program.clone().into(),
                argv: arguments,
                input,
                env: env.edits(),
                env_cleared: env.cleared,
                cwd: Some(cwd),
            }))
        }
    })
}

/// `run.start` of a test case's child: an accepted child instance starts
/// on its thread, its unset output captured, or inherited when `inherit`.
#[cfg(feature = "testing")]
pub fn start(
    bytes: &[u8],
    grants: &Grants,
    environment: &TestEnvironment,
    env_overlay: &super::environment::Environment,
    deadline: Option<Instant>,
    inherit: bool,
) -> wasmtime::Result<Start> {
    let named = match find(bytes, grants, environment, env_overlay)? {
        Found::Ready(encoded) => return Ok(Start::Ready(encoded)),
        Found::Process(request) => return Ok(Start::Process(request)),
        Found::Instance(named) => named,
    };
    Ok(start_named(named, deadline, inherit))
}

pub(crate) fn start_named(
    mut named: Box<Named>,
    deadline: Option<Instant>,
    inherit: bool,
) -> Start {
    let pipes = Arc::new(Pipes::default());
    let (out, err) = (Shared::default(), Shared::default());
    let stream = |to: &Option<Destination>, error: bool, captured: &Shared| match to {
        Some(to) => stream_writer(to, error, &pipes),
        None if inherit => Destination::Inherit.writer(error),
        None => Ok(Box::new(captured.clone()) as Box<dyn Write + Send>),
    };
    let io = match (
        stream(&named.stdout, false, &out),
        stream(&named.stderr, true, &err),
    ) {
        (Ok(out), Ok(err)) => {
            let (out, err) = if named.merge_stderr {
                shared_output(out)
            } else {
                (out, err)
            };
            HostIo {
                out,
                err,
                input: Some(if let Some(file) = named.input_file.take() {
                    match file_input(file, &pipes) {
                        Ok(input) => input,
                        Err(error) => {
                            return Start::Ready(failed(ProcessError::Other {
                                message: error.to_string(),
                            }));
                        }
                    }
                } else if inherit {
                    Box::new(BufReader::new(io::stdin()))
                } else {
                    Box::new(Cursor::new(std::mem::take(&mut named.input)))
                }),
            }
        }
        (Err(error), _) | (_, Err(error)) => {
            return Start::Ready(failed(ProcessError::Other {
                message: error.to_string(),
            }));
        }
    };
    let name = named.name.clone();
    match launch(named, io, deadline, pipes) {
        Ok(running) => Start::Run(ChildRun {
            running,
            name,
            out,
            err,
        }),
        Err(encoded) => Start::Ready(encoded),
    }
}

/// `spawn!` of a named child instance (`std-process.spawn`): each stream
/// `modes` pipes is an in-memory pipe of [`PIPE`] bytes, and the others
/// are the destinations `run!` resolves. cost: one thread and one
/// instance per spawn, as `run!` makes, and one pipe buffer per piped
/// stream; each blocked pipe read or write waits without polling.
pub(crate) fn spawn(
    mut named: Box<Named>,
    modes: [Mode; 3],
    deadline: Option<Instant>,
) -> Result<Spawned, Enc> {
    let pipes = Arc::new(Pipes::default());
    let (mut stdin, mut stdout, mut stderr) = (None, None, None);
    let input: Option<Box<dyn io::BufRead + Send>> = if let Some(file) = named.input_file.take() {
        Some(
            file_input(file, &pipes)
                .map_err(|error| native::finish_error(named.name.clone(), error))?,
        )
    } else {
        match modes[0] {
            Mode::Inherit => Some(Box::new(BufReader::new(io::stdin()))),
            Mode::Null => None,
            Mode::Piped => {
                let (read, write) = tokio::io::duplex(PIPE);
                stdin = Some(Box::new(write) as Writer);
                Some(Box::new(BufReader::new(End(read, Arc::clone(&pipes)))))
            }
        }
    };
    let output = |to: &Option<Destination>, mode, error, end: &mut Option<Reader>| {
        if to.is_some() || mode != Mode::Piped {
            let writer =
                stream_writer(to.as_ref().unwrap_or(&Destination::Inherit), error, &pipes)?;
            return Ok(Box::new(Gated(writer, Arc::clone(&pipes))) as Box<dyn Write + Send>);
        }
        let (read, write) = tokio::io::duplex(PIPE);
        *end = Some(Box::new(read));
        Ok(Box::new(End(write, Arc::clone(&pipes))) as Box<dyn Write + Send>)
    };
    let refused = |error| native::finish_error(named.name.clone(), error);
    let out = output(&named.stdout, modes[1], false, &mut stdout).map_err(refused)?;
    let (out, err) = if named.merge_stderr {
        shared_output(out)
    } else {
        (
            out,
            output(&named.stderr, modes[2], true, &mut stderr).map_err(refused)?,
        )
    };
    Ok(Spawned {
        running: launch(named, HostIo { out, err, input }, deadline, pipes)?,
        stdin,
        stdout,
        stderr,
    })
}

/// A spawned child instance and the program's ends of its pipes.
pub(crate) struct Spawned {
    pub(crate) running: Running,
    pub(crate) stdin: Option<Writer>,
    pub(crate) stdout: Option<Reader>,
    pub(crate) stderr: Option<Reader>,
}

impl Running {
    /// Cancels the instance and closes its pipes, without waiting.
    pub(crate) fn kill(&self) {
        stop_child(&self.stop, &self.pipes, 9);
    }

    /// Unix permits a registered Terminate waiter to handle this notification;
    /// Windows `TerminateProcess` has the same hard-stop behavior as kill.
    pub(crate) fn terminate(&self) {
        #[cfg(unix)]
        self.signals.deliver(hd_run::signals::Kind::Terminate);
        #[cfg(not(unix))]
        self.kill();
    }

    /// Polls the thread result without touching its pipes; cache the terminal
    /// value for repeated polls and the subsequent consuming wait.
    /// cost: O(1) per poll, with one error-message copy only on an error.
    pub(crate) fn try_wait(&mut self) -> wasmtime::Result<Result<Option<i32>, ProcessError>> {
        if self.completed.is_none() {
            match self.result.try_recv() {
                Ok(ended) => self.completed = Some(ended),
                Err(oneshot::error::TryRecvError::Empty) => return Ok(Ok(None)),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.completed = Some(Some(Err("the test child thread panicked".into())));
                }
            }
        }
        match &self.completed {
            Some(None) => Err(Stop::TimeLimit.into()),
            Some(Some(Ok((status, _)))) => Ok(Ok(Some(*status))),
            Some(Some(Err(message))) => Ok(Err(ProcessError::Other {
                message: message.clone(),
            })),
            None => Ok(Ok(None)),
        }
    }

    async fn completion(&mut self) -> Ended {
        let ended = if let Some(ended) = self.completed.take() {
            ended
        } else {
            match (&mut self.result).await {
                Ok(ended) => ended,
                Err(_) => Some(Err("the test child thread panicked".into())),
            }
        };
        match self.relays.finish().await {
            Ok(()) => ended,
            Err(error) => Some(Err(format!("stdio routing: {error}"))),
        }
    }

    /// `Child.wait!`'s task: reads each pipe still attached to its end,
    /// which comes when the instance's host drops, then takes its result.
    pub(crate) async fn wait(
        mut self,
        name: String,
        stdout: Option<Reader>,
        stderr: Option<Reader>,
    ) -> Done {
        let drained = native::pipes(
            async { Ok(()) },
            native::drain(stdout),
            native::drain(stderr),
        )
        .await;
        let (_, out, err) = match drained {
            Ok(drained) => drained,
            Err(error) => {
                return Done::Child(Some(failed(ProcessError::Other {
                    message: format!("read: {error}"),
                })));
            }
        };
        let ended = self.completion().await;
        output(ended, name, &out, &err)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

// cost: one atomic transition, independent of child code and pipe contents.
// The first terminal action wins; a completed child cannot be signalled again.
fn stop_child(stop: &crate::HostInterrupt, pipes: &Pipes, signal: i32) {
    if pipes
        .exit_signal
        .compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        stop.request();
        pipes.close();
    }
}

/// What ends a child instance's pipes: its kill, or its end.
#[derive(Default)]
pub(crate) struct Pipes {
    closed: AtomicBool,
    // 0 while running; positive for a default-action signal; -1 after natural
    // completion. One compare/exchange orders completion against termination.
    exit_signal: AtomicI32,
    woken: Notify,
}

impl Pipes {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.woken.notify_waiters();
    }

    /// Runs `op` on this thread, which is no runtime's: its result, or
    /// `None` once the pipes close.
    fn block_on<T>(&self, op: impl Future<Output = io::Result<T>>) -> Option<io::Result<T>> {
        let runtime = match crate::runtime::io::handle() {
            Ok(runtime) => runtime,
            Err(message) => return Some(Err(io::Error::other(message))),
        };
        runtime.block_on(async {
            let (mut op, mut woken) = (pin!(op), pin!(self.woken.notified()));
            woken.as_mut().enable();
            poll_fn(|cx| {
                if self.closed.load(Ordering::SeqCst) {
                    return Poll::Ready(None);
                }
                if let Poll::Ready(result) = op.as_mut().poll(cx) {
                    return Poll::Ready(Some(result));
                }
                woken.as_mut().poll(cx).map(|()| None)
            })
            .await
        })
    }
}

/// The child's end of an in-memory pipe, read or written by its host.
/// A duplex stream ends the pipe when either end drops; only one
/// direction is used, and the other allocates nothing.
struct End<T>(T, Arc<Pipes>);

impl<T: tokio::io::AsyncRead + Unpin> Read for End<T> {
    /// Closed pipes read as the end of input.
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.1.block_on(self.0.read(bytes)).unwrap_or(Ok(0))
    }
}

impl<T: tokio::io::AsyncWrite + Unpin> Write for End<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.1
            .block_on(self.0.write(bytes))
            .unwrap_or_else(|| Err(io::ErrorKind::BrokenPipe.into()))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A spawned instance's stream to a destination: after its kill nothing
/// more reaches it, as nothing does from a killed process (its host's
/// `stopped` among it).
// Both descriptors write through the same sink before any capture/decoding.
// cost: one shared allocation per merged child and one lock per existing write.
#[derive(Clone)]
struct SharedOutput(Arc<std::sync::Mutex<Box<dyn Write + Send>>>);

impl Write for SharedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .flush()
    }
}

fn shared_output(writer: Box<dyn Write + Send>) -> (Box<dyn Write + Send>, Box<dyn Write + Send>) {
    let shared = SharedOutput(Arc::new(std::sync::Mutex::new(writer)));
    (Box::new(shared.clone()), Box::new(shared))
}

struct Gated(Box<dyn Write + Send>, Arc<Pipes>);

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.1.exit_signal.load(Ordering::SeqCst) > 0 {
            return Ok(bytes.len());
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Starts `named` on its own thread with the streams of `io`, whose
/// pipes `pipes` ends once its host has dropped.
fn launch(
    mut named: Box<Named>,
    io: HostIo,
    deadline: Option<Instant>,
    pipes: Arc<Pipes>,
) -> Result<Running, Enc> {
    let relays = std::mem::take(&mut named.relays);
    let stop = crate::HostInterrupt::new();
    let cancel = stop.clone();
    let cancelled_pipes = Arc::clone(&pipes);
    let signals = hd_run::signals::Domain::new(move |kind| {
        #[cfg(unix)]
        let signal = kind.os_number();
        #[cfg(not(unix))]
        let signal = {
            // This platform only has the existing forced-kill status.
            let _ = kind;
            9
        };
        stop_child(&cancel, &cancelled_pipes, signal);
    });
    let child_signals = signals.clone();
    let (sender, result) = oneshot::channel();
    let (interrupt, ends) = (stop.clone(), Arc::clone(&pipes));
    std::thread::Builder::new()
        .name("hd-test-process".into())
        .stack_size(crate::thread_stack(&named.engine.config))
        .spawn(move || {
            let ended = run(*named, io, deadline, &interrupt, child_signals);
            let signal =
                match ends
                    .exit_signal
                    .compare_exchange(0, -1, Ordering::SeqCst, Ordering::SeqCst)
                {
                    Ok(_) => 0,
                    Err(signal) => signal,
                };
            ends.close();
            // The waiting task may be gone: its abort dropped the result.
            let _ = sender.send(ended.map(|ended| {
                if signal > 0 {
                    Ok((128 + signal, Some(signal)))
                } else {
                    ended
                }
            }));
        })
        .map(|_| Running {
            stop,
            #[cfg(unix)]
            signals,
            pipes,
            result,
            completed: None,
            relays,
        })
        .map_err(|error| not_run(&error.to_string()))
}

/// The encoded `ProcessOutput` of a child that ended, with its output.
fn output(ended: Ended, program: String, stdout: &[u8], stderr: &[u8]) -> Done {
    output_as(ended, program, stdout, stderr, false)
}

fn output_as(
    ended: Ended,
    program: String,
    stdout: &[u8],
    stderr: &[u8],
    capture_bytes: bool,
) -> Done {
    if capture_bytes {
        let result = match ended {
            None => return Done::Child(None),
            Some(Ok((status, signal))) => Ok(ProcessOutputBytes {
                stdout: stdout.to_vec(),
                stderr: stderr.to_vec(),
                status,
                signal,
                program,
            }),
            Some(Err(message)) => Err(ProcessError::Other { message }),
        };
        return Done::Child(Some(encode(&result)));
    }
    let output = match ended {
        None => return Done::Child(None),
        Some(Ok((status, signal))) => Ok(ProcessOutput {
            stdout: String::from_utf8_lossy(stdout).into_owned(),
            stderr: String::from_utf8_lossy(stderr).into_owned(),
            status,
            signal,
            program,
        }),
        Some(Err(message)) => Err(ProcessError::Other { message }),
    };
    Done::Child(Some(encode(&output)))
}

/// Runs the child to its end on the current thread. `interrupt` stops
/// it: its host checks the flag at every host call, in its waits and at
/// epoch ticks.
fn run(
    child: Named,
    io: HostIo,
    deadline: Option<Instant>,
    interrupt: &crate::HostInterrupt,
    signals: hd_run::signals::Domain,
) -> Ended {
    let name = child.name;
    let result = {
        let mut host = Host::new(io, child.args, name.clone(), child.grants, None);
        host.reactor.signal_domain = Some(signals);
        host.env_overlay = child.env;
        host.c_libraries = child.c;
        host.environment = Some(TestEnvironment {
            cwd: child.cwd,
            program: name,
            children: Vec::new(),
        });
        // A named child uses the ordinary Process provider, not test names.
        host.set_deadline(deadline);
        host.interrupt = Some(Arc::clone(&interrupt.flag));
        *interrupt
            .waker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(host.reactor.waker());
        if interrupt.flag.load(Ordering::Relaxed) {
            interrupt.request();
        }
        match child
            .engine
            .instantiate_host(&child.module, host)
            .map_err(|error| format!("{error:?}"))
        {
            Ok(mut instance) => Ok(match instance.init() {
                Outcome::Exit(0) => hd_run::drive(&mut instance, usize::MAX),
                other => other,
            }),
            Err(message) => Err(message),
        }
    };
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return None;
    }
    Some(match result {
        Ok(Outcome::Exit(status)) => Ok((i32::from(status), None)),
        Ok(Outcome::Panic(_)) => Ok((3, None)),
        Ok(Outcome::Internal(message)) | Err(message) => Err(message),
    })
}

impl Named {
    pub(crate) fn route(&mut self, mut prepared: super::routing::Prepared) {
        self.input_file = prepared.slots[0].take();
        if let Some(file) = prepared.slots[1].take() {
            self.stdout = Some(Destination::File(Arc::new(file)));
        }
        if let Some(file) = prepared.slots[2].take() {
            self.stderr = Some(Destination::File(Arc::new(file)));
        }
        self.relays = std::mem::take(&mut prepared.relays);
    }
}

// Pipes retain cancellation-aware IO inside embedded children. Regular files
// retain the ordinary direct path; no relay or extra per-byte copy is added.
fn file_input(file: std::fs::File, pipes: &Arc<Pipes>) -> io::Result<Box<dyn io::BufRead + Send>> {
    if file.metadata()?.is_file() {
        return Ok(Box::new(BufReader::new(file)));
    }
    Ok(Box::new(BufReader::new(End(
        super::streams::async_reader(file)?,
        Arc::clone(pipes),
    ))))
}

fn stream_writer(
    to: &Destination,
    error: bool,
    pipes: &Arc<Pipes>,
) -> io::Result<Box<dyn Write + Send>> {
    if let Destination::File(file) = to
        && !file.metadata()?.is_file()
    {
        return Ok(Box::new(End(
            super::streams::async_writer(file.try_clone()?)?,
            Arc::clone(pipes),
        )));
    }
    to.writer(error)
}

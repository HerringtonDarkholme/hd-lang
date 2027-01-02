//! A child of `Process.run!` on Windows runs as one task on the `hd-io` runtime, which
//! spawns it in a Job of its own, feeds its standard input and reads its standard output
//! and error together, then reaps it. The task delivers the output for `.finish` to
//! encode.
//!
//! Cancelling the operation drops the task, which kills the child and its
//! descendants (`std-process.cancel`) and then reaps the child.

use std::future::{Future, poll_fn};
use std::io;
use std::path::PathBuf;
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::task::Poll;

use hd_run::stdio::Destination;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};

use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject};

type ProcessChild = Box<dyn ChildWrapper>;

use super::command::{Accepted, failed};
use super::streams::Reader;
use crate::abi::{ProcessError, ProcessOutput, ProcessOutputBytes, Stdio as OutputDestination};
use crate::codec::{Enc, encode};
use crate::runtime::reactor::Done;

/// The most bytes one read of an output pipe takes.
const PIPE_CHUNK: usize = 8192;

/// A child to run: the program, its arguments, its standard input, the
/// pairs added to its environment, and the working directory it starts in
/// (the process's own when `None`).
#[derive(Default)]
pub struct Request {
    pub inherit: bool,
    pub merge_stderr: bool,
    pub(super) sources: Option<super::routing::Sources>,
    pub(super) routed: super::routing::Prepared,
    pub name: String,
    // Resolution retains native path bytes; `name` stays the caller's HD text.
    pub program: std::ffi::OsString,
    pub argv: Vec<String>,
    pub input: Vec<u8>,
    pub env: Vec<(String, Option<String>)>,
    pub env_cleared: bool,
    pub cwd: Option<PathBuf>,
    pub stdout: Option<Destination>,
    pub stderr: Option<Destination>,
}

/// A child's standard output, standard error, status, and the signal
/// that ended it.
pub type Output = (Vec<u8>, Vec<u8>, i32, Option<i32>);

/// What the task delivers: the program, for the error text, and how its
/// run ended.
pub struct Ran {
    name: String,
    inherit: bool,
    result: io::Result<Output>,
}

/// The encoded result of a start that cannot run its task.
pub(crate) fn not_run(name: &str, error: &str) -> Enc {
    failed(ProcessError::Other {
        message: format!("cannot run {name:?}: {error}"),
    })
}

impl Request {
    /// The child of a command that the host accepted.
    pub(crate) fn of(accepted: Accepted) -> Self {
        let Accepted { command, name } = accepted;
        let destination = |stream: &Option<OutputDestination>| match stream {
            Some(OutputDestination::Inherit) => Some(Destination::Inherit),
            Some(OutputDestination::Null) => Some(Destination::Null),
            Some(OutputDestination::Append { path }) => {
                Some(Destination::Append(PathBuf::from(&path.0)))
            }
            // `Piped` is the capture `run!` makes anyway; `spawn` reads it itself.
            Some(
                OutputDestination::Piped
                | OutputDestination::Stdout
                | OutputDestination::Handle { .. },
            )
            | None => None,
        };
        Request {
            inherit: false,
            merge_stderr: matches!(command.stderr, Some(OutputDestination::Stdout)),
            sources: None,
            routed: super::routing::Prepared::default(),
            stdout: destination(&command.stdout),
            stderr: destination(&command.stderr),
            name: name.unwrap_or_else(|| command.program.clone()),
            program: command.program.into(),
            argv: command.args,
            input: (command.stdin_bytes).unwrap_or_else(|| command.stdin.into_bytes()),
            env: command.env,
            env_cleared: command.env_cleared,
            cwd: command.current_dir.map(|dir| PathBuf::from(dir.0)),
        }
    }

    /// The task: runs the child to its end.
    pub async fn run(mut self) -> Done {
        let result = async {
            self.program = super::lookup::required(
                self.program.clone(),
                self.cwd.clone(),
                self.env.clone(),
                self.env_cleared,
            )
            .await?;
            if let Some(sources) = self.sources.take() {
                self.routed = sources.prepare().await?;
            }
            run_child(&mut self).await
        }
        .await;
        Done::Process(Ran {
            inherit: self.inherit,
            name: self.name,
            result,
        })
    }
}

/// `run.finish`'s result: the output, or why the program did not run.
#[must_use]
pub fn finish(ran: Ran) -> Enc {
    match ran.result {
        Ok((_, _, status, _)) if ran.inherit => encode(&Ok::<_, ProcessError>(status)),
        Ok((out, err, status, signal)) => encode(&Ok::<_, ProcessError>(ProcessOutput {
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            status,
            signal,
            program: ran.name,
        })),
        Err(err) => failed(run_error(ran.name, &err)),
    }
}

/// The same collected bytes as `finish`, without UTF-8 decoding or re-encoding.
/// cost: encode each output byte once, using the existing process task.
#[must_use]
pub fn finish_bytes(ran: Ran) -> Enc {
    match ran.result {
        Ok((stdout, stderr, status, signal)) => {
            encode(&Ok::<_, ProcessError>(ProcessOutputBytes {
                stdout,
                stderr,
                status,
                signal,
                program: ran.name,
            }))
        }
        Err(error) => encode(&Err::<ProcessOutputBytes, _>(run_error(ran.name, &error))),
    }
}

fn run_error(program: String, error: &io::Error) -> ProcessError {
    if error.to_string() == super::STALE {
        return ProcessError::Other {
            message: super::STALE.into(),
        };
    }
    match crate::runtime::native_io::error_kind(error) {
        io::ErrorKind::NotFound => ProcessError::NotFound { program },
        io::ErrorKind::PermissionDenied => ProcessError::PermissionDenied { program },
        _ => ProcessError::Other {
            message: format!("cannot run {program:?}: {error}"),
        },
    }
}

/// The encoded result of a child that did not start, as `finish` reports it.
pub(crate) fn finish_error(name: String, error: io::Error) -> Enc {
    finish(Ran {
        name,
        inherit: false,
        result: Err(error),
    })
}

#[cfg(feature = "testing")]
impl Ran {
    pub fn into_result(self) -> io::Result<Output> {
        self.result
    }
}

/// How `spawn` connects one of the child's streams
/// (`std-process.spawn.streams`): an unset stream is inherited.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Inherit,
    Null,
    Piped,
}

/// The mode of `stream` for `spawn`; an `Append` output is the request's
/// destination, which `destinations` already resolved.
pub(crate) fn mode(stream: Option<&OutputDestination>) -> Mode {
    match stream {
        Some(OutputDestination::Null) => Mode::Null,
        Some(OutputDestination::Piped) => Mode::Piped,
        Some(
            OutputDestination::Inherit
            | OutputDestination::Append { .. }
            | OutputDestination::Stdout
            | OutputDestination::Handle { .. },
        )
        | None => Mode::Inherit,
    }
}

fn stdio(mode: Mode) -> Stdio {
    match mode {
        Mode::Inherit => Stdio::inherit(),
        Mode::Null => Stdio::null(),
        Mode::Piped => Stdio::piped(),
    }
}

// cost: one output setup per spawn. Merged output owns a single stream before
// either descriptor is inherited, rather than merging independently read chunks.
fn configure_outputs(
    command: &mut Command,
    request: &Request,
    capture: bool,
) -> io::Result<Option<Reader>> {
    let routed_stdout = request.routed.slots[1]
        .as_ref()
        .map(|file| {
            file.try_clone()
                .map(|file| Destination::File(std::sync::Arc::new(file)))
        })
        .transpose()?;
    let stdout = routed_stdout.as_ref().or(request.stdout.as_ref());
    if request.merge_stderr {
        let merged = hd_run::stdio::merged_output(stdout, capture)?;
        command.stdout(merged.stdout).stderr(merged.stderr);
        // Rust's `ChildStdout` needs an asynchronous handle, and `std::io::pipe` gives a
        // synchronous one.
        let reader = |file| Box::new(tokio::fs::File::from_std(file)) as Reader;
        return Ok(merged.reader.map(reader));
    }
    if let Some(output) = stdout {
        command.stdout(output.process()?);
    }
    if let Some(output) = &request.stderr {
        command.stderr(output.process()?);
    }
    if let Some(file) = &request.routed.slots[2] {
        command.stderr(Stdio::from(file.try_clone()?));
    }
    Ok(None)
}

/// A started child and its piped streams.
pub(crate) struct Started {
    pub(crate) group: Group,
    pub(crate) id: u32,
    pub(crate) stdin: Option<ChildStdin>,
    pub(crate) stdout: Option<Reader>,
    pub(crate) stderr: Option<tokio::process::ChildStderr>,
}

/// `spawn`'s child: the request's program in a process group (a Job on
/// Windows) of its own, each stream as `modes` gives it. Called on the
/// `hd-io` runtime's context, which reaps it.
// cost: one process per `spawn!`, its setup linear in the command.
pub(crate) fn spawn(request: &mut Request, modes: [Mode; 3]) -> io::Result<Started> {
    // cost: one process per `spawn!`; setup is linear in its arguments and
    // environment, and at most the two output descriptor opens.
    let mut command = command(request);
    command
        .stdin(stdio(modes[0]))
        .stdout(stdio(modes[1]))
        .stderr(stdio(modes[2]));
    if let Some(file) = &request.routed.slots[0] {
        command.stdin(Stdio::from(file.try_clone()?));
    }
    let merged = configure_outputs(&mut command, request, modes[1] == Mode::Piped)?;
    // cost: one process start, as `run!` makes.
    let mut child = CommandWrap::from(command).wrap(JobObject).spawn()?;
    // cost: one process start, as `run!` makes.
    // Command retains explicitly configured writer descriptors for another
    // spawn. Close the parent's copies before waiting for shared-pipe EOF.
    request.routed.slots = [None, None, None];
    let (stdin, stdout, stderr, id) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
        child.id(),
    );
    let stdout = merged.or_else(|| stdout.map(|pipe| Box::new(pipe) as Reader));
    Ok(Started {
        group: Group::new(child, std::mem::take(&mut request.routed.relays)),
        id: id.unwrap_or(0),
        stdin,
        stdout,
        stderr,
    })
}

/// `Child.wait!`'s task (`std-process.child.wait`): closes the child's
/// input, reads each pipe still attached to its end, then reaps it, so a
/// full pipe the program does not read cannot stall the child.
pub(crate) async fn wait(
    name: String,
    mut group: Group,
    stdout: Option<Reader>,
    stderr: Option<Reader>,
) -> Done {
    let result = async {
        let (_, out, err) = pipes(async { Ok(()) }, drain(stdout), drain(stderr)).await?;
        let (status, signal) = group.reap().await?;
        Ok((out, err, status, signal))
    }
    .await;
    Done::Process(Ran {
        name,
        inherit: false,
        result,
    })
}

/// The command of `request`: its program, arguments, directory and
/// environment, in a process group of its own.
fn command(request: &Request) -> Command {
    // cost: argument bytes plus E log E indexed edits in std Command for E
    // environment edits; no repeated scan of the inherited environment.
    let mut command = Command::new(&request.program);
    command
        .args(&request.argv)
        // A backstop: `Group` kills and reaps the child itself.
        .kill_on_drop(true);
    if let Some(cwd) = &request.cwd {
        command.current_dir(cwd);
    }
    // Cost: std Command indexes the ordered edits by OS environment key.
    // Clearing suppresses inheritance; a later edit for a name wins.
    if request.env_cleared {
        command.env_clear();
    }
    for (name, value) in &request.env {
        if let Some(value) = value {
            command.env(name, value);
        } else {
            command.env_remove(name);
        }
    }
    command
}

/// Spawns the child, feeds its input while draining both outputs, and
/// reaps it once both outputs close.
async fn run_child(request: &mut Request) -> io::Result<Output> {
    // cost: one process per requested child; setup is linear in its input.
    let mut command = command(request);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if request.inherit {
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    }
    let merged = configure_outputs(&mut command, request, !request.inherit)?;
    // The wrapper creates the child suspended, assigns it to its Job, and
    // resumes it only after assignment. Even its first descendant belongs
    // to that Job. Group owns the wrapper until abort or normal completion.
    let mut child = CommandWrap::from(command).wrap(JobObject).spawn()?;
    // Command retains explicitly configured writer descriptors for another
    // spawn. Close the parent's copies before waiting for shared-pipe EOF.
    request.routed.slots = [None, None, None];
    let (stdin, stdout, stderr) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
    );
    let stdout = merged.or_else(|| stdout.map(|pipe| Box::new(pipe) as Reader));
    let mut group = Group::new(child, std::mem::take(&mut request.routed.relays));
    let piped = pipes(feed(stdin, &request.input), drain(stdout), drain(stderr)).await;
    match piped {
        Ok((written, out, err)) => {
            let (status, signal) = group.reap().await?;
            // A child may close its input without reading all of it; that
            // does not void its output or status.
            if let Err(error) = written
                && error.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(error);
            }
            Ok((out, err, status, signal))
        }
        Err(error) => {
            // A descendant may hold the pipes open: end the whole group.
            group.kill();
            group.reap().await?;
            Err(error)
        }
    }
}

/// Writes the child's input, then closes it so the child reads its end.
async fn feed(stdin: Option<ChildStdin>, input: &[u8]) -> io::Result<()> {
    let Some(mut stdin) = stdin else {
        return Ok(());
    };
    stdin.write_all(input).await
}

/// Reads one output to its end.
pub(crate) async fn drain(pipe: Option<impl AsyncRead + Unpin>) -> io::Result<Vec<u8>> {
    let Some(mut pipe) = pipe else {
        return Ok(Vec::new());
    };
    let mut bytes = Vec::new();
    let mut chunk = vec![0; PIPE_CHUNK];
    loop {
        let n = pipe.read(&mut chunk).await?;
        if n == 0 {
            return Ok(bytes);
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
}

/// Runs the input writer and both output readers together. A failed
/// read ends them all at once; the writer's result is kept for the caller.
pub(crate) async fn pipes(
    writer: impl Future<Output = io::Result<()>>,
    out: impl Future<Output = io::Result<Vec<u8>>>,
    err: impl Future<Output = io::Result<Vec<u8>>>,
) -> io::Result<(io::Result<()>, Vec<u8>, Vec<u8>)> {
    let (mut writer, mut out, mut err) = (pin!(writer), pin!(out), pin!(err));
    let (mut written, mut out_bytes, mut err_bytes) = (None, None, None);
    poll_fn(|cx| {
        if written.is_none()
            && let Poll::Ready(result) = writer.as_mut().poll(cx)
        {
            written = Some(result);
        }
        if out_bytes.is_none()
            && let Poll::Ready(result) = out.as_mut().poll(cx)
        {
            out_bytes = Some(result?);
        }
        if err_bytes.is_none()
            && let Poll::Ready(result) = err.as_mut().poll(cx)
        {
            err_bytes = Some(result?);
        }
        if written.is_some()
            && out_bytes.is_some()
            && err_bytes.is_some()
            && let (Some(written), Some(out), Some(err)) =
                (written.take(), out_bytes.take(), err_bytes.take())
        {
            return Poll::Ready(Ok((written, out, err)));
        }
        Poll::Pending
    })
    .await
}

/// The child and the tree of processes it starts, until the child is
/// reaped. Dropping it before then, as an abort drops the task, kills the
/// tree and leaves the child to a task that reaps it.
pub(crate) struct Group {
    child: Option<ProcessChild>,
    completed: Option<(i32, Option<i32>)>,
    /// Whether hd ended the child while it ran (`std-process.output.signal.windows`).
    killed: bool,
    relays: super::streams::Relays,
}

impl Group {
    fn new(child: ProcessChild, relays: super::streams::Relays) -> Group {
        Group {
            child: Some(child),
            completed: None,
            killed: false,
            relays,
        }
    }

    /// Kills the child and its descendants: the wrapper assigned it to its Job before
    /// it ran, and ends that whole Job. Windows has no signal that a child may catch, so
    /// `terminate` is this too. One that ended leaves its Job, without an end to the
    /// descendants.
    pub(crate) fn kill(&mut self) {
        if let Some(child) = &mut self.child {
            // A child that ended by itself keeps its own status.
            self.killed |= matches!(child.inner_mut().try_wait(), Ok(None));
            let _ = child.start_kill();
        }
    }

    /// Rust/Tokio `try_wait` semantics: one nonblocking OS poll, cached after
    /// exit. Pipes are owned separately and remain untouched.
    /// cost: O(1) per poll, no work proportional to buffered output.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<(i32, Option<i32>)>> {
        if let Some(status) = self.completed {
            return Ok(Some(status));
        }
        let Some(child) = &mut self.child else {
            return Err(io::Error::other("the child was already reaped"));
        };
        let status = child.inner_mut().try_wait()?;
        let Some(status) = status else {
            return Ok(None);
        };
        let status = status_value(status, self.killed);
        self.completed = Some(status);
        self.child = None;
        Ok(Some(status))
    }

    /// Waits for the child to exit and reaps it: its status, 128 plus the
    /// signal number for a child a signal ended, and that signal.
    /// Descendants still running are left running.
    async fn reap(&mut self) -> io::Result<(i32, Option<i32>)> {
        if let Some(status) = self.completed {
            self.relays.finish().await?;
            return Ok(status);
        }
        let Some(child) = &mut self.child else {
            return Err(io::Error::other("the child was already reaped"));
        };
        let status = wait_child(child).await?;
        self.relays.finish().await?;
        self.child = None;
        let status = status_value(status, self.killed);
        self.completed = Some(status);
        Ok(status)
    }
}

/// The Job wrapper's wait includes descendants. Normal completion instead
/// waits only for the direct child, after both output pipes have closed.
async fn wait_child(child: &mut ProcessChild) -> io::Result<ExitStatus> {
    child.inner_mut().wait().await
}

/// The exit code that the Job wrapper gives the processes it ends.
const ENDED_BY_JOB: i32 = 1;

/// The status a program sees: the exit code. Windows ends no child by a signal, so one
/// that hd `killed` is reported as SIGKILL's. Any code but the Job's is the child's own:
/// it ended just before.
fn status_value(status: ExitStatus, killed: bool) -> (i32, Option<i32>) {
    match status.code() {
        Some(ENDED_BY_JOB) if killed => (128 + 9, Some(9)),
        code => (code.unwrap_or(128), None),
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.start_kill();
        // Reap it rather than leave it to tokio's best-effort orphan reaper.
        // The runtime started before this child did.
        if let Ok(runtime) = crate::runtime::io::handle() {
            runtime.spawn(async move {
                let _ = wait_child(&mut child).await;
            });
        }
    }
}

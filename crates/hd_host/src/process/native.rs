//! `Process.run!`: `.start` checks the grant
//! and the arguments on the program thread, and a refusal returns at once.
//! Otherwise the child runs as one task on the `hd-io` runtime, which
//! spawns it in a process group of its own, feeds its standard input and
//! reads its standard output and error together, then reaps it. The task
//! delivers the output for `.finish` to encode.
//!
//! Cancelling the operation drops the task, which kills the child and its
//! descendants (`std-process.cancel`) and then reaps the child: on Unix
//! its process group, on Windows its Job object (audit §5.3 Q1). The
//! child is reaped only after both output pipes close, so its process
//! group ID cannot be reused while the group can still be killed.

use std::future::{Future, poll_fn};
use std::io;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::task::Poll;

use hd_run::{Grants, stdio::Destination};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};

#[cfg(not(windows))]
use tokio::process::Child;

#[cfg(windows)]
use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject};

#[cfg(windows)]
type ProcessChild = Box<dyn ChildWrapper>;
#[cfg(not(windows))]
type ProcessChild = Child;

use crate::abi::{
    Command as Call, ProcessError, ProcessOutput, ProcessOutputBytes, Stdio as OutputDestination,
};
use crate::codec::{Dec, Enc, Wire, encode};
use crate::runtime::reactor::Done;

/// The program's end of a spawned child's output pipe.
pub(crate) use super::streams::Reader;
/// The program's end of a spawned child's input pipe.
pub(crate) use super::streams::Writer;

/// The most bytes one read of an output pipe takes.
const PIPE_CHUNK: usize = 8192;

/// What `.start` decides.
pub enum Start {
    /// The encoded result of a refused start: no child runs.
    Refused(Enc),
    /// A child to run. Keep the wide native request out of the refusal enum.
    Run(Box<Request>),
}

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

/// `run.start`'s checks, in the Node host's order: the grant, the empty
/// name, then NUL bytes, then the working directory. `cwd` is the directory
/// a relative `current_dir` is from (the process's own when `None`).
pub fn start(bytes: &[u8], grants: &Grants, cwd: Option<&Path>) -> hd_engine::Result<Start> {
    let call = Call::dec(&mut Dec::new(bytes))?;
    if !grants.covers_name("Process", &call.program) {
        return Ok(Start::Refused(failed(ProcessError::NotGranted)));
    }
    if call.program.is_empty() {
        return Ok(Start::Refused(failed(ProcessError::NotFound {
            program: call.program,
        })));
    }
    if let Some(message) = validate(&call) {
        return Ok(Start::Refused(failed(ProcessError::Other { message })));
    }
    let dir = match resolve_dir(&call, cwd) {
        Ok(dir) => dir,
        Err(message) => return Ok(Start::Refused(failed(ProcessError::Other { message }))),
    };
    let (stdout, stderr) = match destinations(&call, grants, cwd) {
        Ok(streams) => streams,
        Err(error) => return Ok(Start::Refused(failed(error))),
    };
    let merge_stderr = matches!(call.stderr, Some(OutputDestination::Stdout));
    Ok(Start::Run(Box::new(Request {
        merge_stderr,
        sources: None,
        routed: super::routing::Prepared::default(),
        stdout,
        stderr,
        inherit: false,
        program: call.program.clone().into(),
        name: call.program,
        argv: call.args,
        input: call.stdin_bytes.unwrap_or_else(|| call.stdin.into_bytes()),
        env: call.env,
        env_cleared: call.env_cleared,
        cwd: dir,
    })))
}

/// Resolve and grant-check both destinations before opening either of them.
/// Output paths are from the caller's directory, independently of `current_dir`.
pub(crate) fn destinations(
    call: &Call,
    grants: &Grants,
    cwd: Option<&Path>,
) -> Result<(Option<Destination>, Option<Destination>), ProcessError> {
    let paths = [&call.stdout, &call.stderr];
    let append = paths
        .iter()
        .any(|stream| matches!(stream, Some(OutputDestination::Append { .. })));
    let base = if append {
        match cwd {
            Some(base) => base.to_path_buf(),
            None => std::env::current_dir().map_err(|error| ProcessError::Other {
                message: format!("cannot resolve output directory: {error}"),
            })?,
        }
    } else {
        PathBuf::new()
    };
    for stream in paths {
        if let Some(OutputDestination::Append { path }) = stream
            && !grants.covers_path("FsWrite", Path::new(&path.0), &base)
        {
            return Err(ProcessError::OutputNotGranted {
                path: path.0.clone(),
            });
        }
    }
    // `Piped` is the capture `run!` makes anyway; `spawn` reads it itself.
    let resolve = |stream: &Option<OutputDestination>| {
        stream.as_ref().and_then(|stream| match stream {
            OutputDestination::Inherit => Some(Destination::Inherit),
            OutputDestination::Null => Some(Destination::Null),
            OutputDestination::Append { path } => Some(Destination::Append(base.join(&path.0))),
            OutputDestination::Piped
            | OutputDestination::Stdout
            | OutputDestination::Handle { .. } => None,
        })
    };
    Ok((resolve(&call.stdout), resolve(&call.stderr)))
}

/// The directory a child starts in: `current_dir`, from `base` when it is
/// relative, or `base` itself. A directory that does not exist is refused
/// here, so a missing directory is not read as a missing program.
pub(crate) fn resolve_dir(call: &Call, base: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let dir = match (&call.current_dir, base) {
        (Some(dir), Some(base)) => Some(base.join(&dir.0)),
        (Some(dir), None) => Some(PathBuf::from(&dir.0)),
        (None, base) => base.map(Path::to_path_buf),
    };
    if let (Some(given), Some(dir)) = (&call.current_dir, &dir)
        && !dir.is_dir()
    {
        return Err(format!("working directory not found: {}", given.0));
    }
    Ok(dir)
}

/// The encoded result of a start that cannot run its task.
pub(crate) fn not_run(name: &str, error: &str) -> Enc {
    failed(ProcessError::Other {
        message: format!("cannot run {name:?}: {error}"),
    })
}

/// `run`'s result for a program that did not run.
pub(crate) fn failed(error: ProcessError) -> Enc {
    encode(&Err::<ProcessOutput, _>(error))
}

impl Request {
    pub(crate) fn inherit_environment(&mut self, parent: &super::environment::Environment) {
        if self.env_cleared || parent.is_default() {
            return;
        }
        let selected = parent.child(&self.env, false);
        self.env = selected.edits();
        self.env_cleared = selected.cleared;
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
    if error.to_string() == super::routing::STALE {
        return ProcessError::Other {
            message: super::routing::STALE.into(),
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

/// The first reason a command cannot start, in the Node host's order.
pub(crate) fn validate(call: &Call) -> Option<String> {
    if call.program.contains('\0') {
        return Some("program name contains a NUL byte".into());
    }
    if let Some(index) = call.args.iter().position(|arg| arg.contains('\0')) {
        return Some(format!("process argument {index} contains a NUL byte"));
    }
    if let Some(index) = call
        .env
        .iter()
        .position(|(name, _)| name.is_empty() || name.contains(['=', '\0']))
    {
        return Some(format!(
            "process environment name {index} is empty or holds = or a NUL byte"
        ));
    }
    if let Some(index) = call
        .env
        .iter()
        .position(|(_, value)| value.as_ref().is_some_and(|value| value.contains('\0')))
    {
        return Some(format!(
            "process environment value {index} contains a NUL byte"
        ));
    }
    if call
        .current_dir
        .as_ref()
        .is_some_and(|dir| dir.0.contains('\0'))
    {
        return Some("working directory contains a NUL byte".into());
    }
    if matches!(call.stdout, Some(OutputDestination::Stdout)) {
        return Some("Stdio.Stdout is valid only for stderr".into());
    }
    for (name, stream) in [("stdout", &call.stdout), ("stderr", &call.stderr)] {
        if let Some(OutputDestination::Append { path }) = stream
            && path.0.contains('\0')
        {
            return Some(format!("{name} output path contains a NUL byte"));
        }
    }
    None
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

// Rust ChildStdout requires an asynchronous Windows HANDLE. std::io::pipe
// returns a synchronous pipe there, so use Tokio's file blocking adapter;
// Unix retains the ordinary nonblocking child-pipe adapter.
#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "the Unix branch can fail; the Windows branch cannot"
    )
)]
fn merged_reader(reader: std::fs::File) -> io::Result<Reader> {
    #[cfg(windows)]
    {
        Ok(Box::new(tokio::fs::File::from_std(reader)))
    }
    #[cfg(not(windows))]
    {
        let reader = std::process::ChildStdout::from(std::os::fd::OwnedFd::from(reader));
        Ok(Box::new(tokio::process::ChildStdout::from_std(reader)?))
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
        return merged.reader.map(merged_reader).transpose();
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
    #[cfg(windows)]
    let mut child = CommandWrap::from(command).wrap(JobObject).spawn()?;
    // cost: one process start, as `run!` makes.
    #[cfg(not(windows))]
    // cost: one child start, O(argv/environment bytes); no locked asynchronous IO.
    let mut child = hd_base::process::synchronized(|| command.spawn())?;
    // Command retains explicitly configured writer descriptors for another
    // spawn. Close the parent's copies before waiting for shared-pipe EOF.
    #[cfg(not(windows))]
    drop(command);
    request.routed.slots = [None, None, None];
    #[cfg(windows)]
    let (stdin, stdout, stderr, id) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
        child.id(),
    );
    #[cfg(not(windows))]
    let (stdin, stdout, stderr, id) = (
        child.stdin.take(),
        child.stdout.take(),
        child.stderr.take(),
        child.id(),
    );
    let stdout = merged.or_else(|| stdout.map(|pipe| Box::new(pipe) as Reader));
    Ok(Started {
        group: Group::new(child, std::mem::take(&mut request.routed.relays))?,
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
    #[cfg(unix)]
    command.process_group(0);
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
    #[cfg(windows)]
    let mut child = CommandWrap::from(command).wrap(JobObject).spawn()?;
    #[cfg(not(windows))]
    // cost: one child start, O(argv/environment bytes); no locked asynchronous IO.
    let mut child = hd_base::process::synchronized(|| command.spawn())?;
    // Command retains explicitly configured writer descriptors for another
    // spawn. Close the parent's copies before waiting for shared-pipe EOF.
    #[cfg(not(windows))]
    drop(command);
    request.routed.slots = [None, None, None];
    #[cfg(windows)]
    let (stdin, stdout, stderr) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
    );
    #[cfg(not(windows))]
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let stdout = merged.or_else(|| stdout.map(|pipe| Box::new(pipe) as Reader));
    let mut group = Group::new(child, std::mem::take(&mut request.routed.relays))?;
    #[cfg(unix)]
    if request.inherit {
        group.foreground = group
            .child
            .as_ref()
            .and_then(Child::id)
            .map(hd_run::foreground::Foreground::give_to)
            .transpose()?
            .flatten();
    }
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
    #[cfg(unix)]
    foreground: Option<hd_run::foreground::Foreground>,
    child: Option<ProcessChild>,
    completed: Option<(i32, Option<i32>)>,
    tree: Tree,
    relays: super::streams::Relays,
}

impl Group {
    fn new(child: ProcessChild, relays: super::streams::Relays) -> io::Result<Group> {
        let tree = Tree::of(&child)?;
        Ok(Group {
            #[cfg(unix)]
            foreground: None,
            child: Some(child),
            completed: None,
            tree,
            relays,
        })
    }

    /// Kills the child and its descendants.
    pub(crate) fn kill(&mut self) {
        if let Some(child) = &mut self.child {
            self.tree.kill(child);
        }
    }

    /// Requests termination without waiting; a reaped leader is never signalled.
    pub(crate) fn terminate(&mut self) {
        if let Some(child) = &mut self.child {
            self.tree.terminate(child);
        }
    }

    /// Rust/Tokio `try_wait` semantics: one nonblocking OS poll, cached after
    /// exit. Pipes are owned separately and remain untouched. Releasing the
    /// process tree here also prevents killing a reused process-group id.
    /// cost: O(1) per poll, no work proportional to buffered output.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<(i32, Option<i32>)>> {
        if let Some(status) = self.completed {
            return Ok(Some(status));
        }
        let Some(child) = &mut self.child else {
            return Err(io::Error::other("the child was already reaped"));
        };
        #[cfg(windows)]
        let status = child.inner_mut().try_wait()?;
        #[cfg(not(windows))]
        let status = child.try_wait()?;
        let Some(status) = status else {
            return Ok(None);
        };
        let status = status_value(status);
        self.completed = Some(status);
        self.child = None;
        self.tree.release();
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
        self.tree.release();
        let status = status_value(status);
        self.completed = Some(status);
        Ok(status)
    }
}

/// The Job wrapper's wait includes descendants. Normal completion instead
/// waits only for the direct child, after both output pipes have closed.
async fn wait_child(child: &mut ProcessChild) -> io::Result<ExitStatus> {
    #[cfg(windows)]
    return child.inner_mut().wait().await;
    #[cfg(not(windows))]
    child.wait().await
}

/// The status a program sees: the exit code, or on Unix 128 plus the number
/// of the signal that ended the child (`std-process.child.signal`), with
/// that signal (`std-process.output.signal`).
fn status_value(status: ExitStatus) -> (i32, Option<i32>) {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return (128 + signal, Some(signal));
    }
    (status.code().unwrap_or(128), None)
}

impl Drop for Group {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        self.tree.kill(&mut child);
        // Reap it rather than leave it to tokio's best-effort orphan reaper.
        // The runtime started before this child did.
        if let Ok(runtime) = crate::runtime::io::handle() {
            runtime.spawn(async move {
                let _ = wait_child(&mut child).await;
            });
        }
    }
}

/// On Unix the child leads a process group of its own; the group's ID is
/// the child's process ID. Until its leader is reaped the group is in the
/// table an unhandled Ctrl-C kills (`hd_run::groups`, `cli.cancel.kill`).
#[cfg(unix)]
struct Tree(Option<rustix::process::Pid>, Option<hd_run::groups::Lease>);

#[cfg(unix)]
impl Tree {
    fn of(child: &Child) -> io::Result<Tree> {
        let pgid = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .and_then(rustix::process::Pid::from_raw);
        let lease = pgid
            .map(|pgid| hd_run::groups::register(pgid.as_raw_nonzero().get()))
            .transpose()
            .map_err(io::Error::other)?;
        Ok(Tree(pgid, lease))
    }

    /// Kills the group. Only called while its leader is not reaped, so
    /// the group's ID cannot have been reused.
    fn kill(&mut self, _child: &mut Child) {
        if let Some(pgid) = self.0 {
            let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
        }
    }

    /// Unix termination is catchable SIGTERM to the same owned process group.
    fn terminate(&mut self, _child: &mut Child) {
        if let Some(pgid) = self.0 {
            let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::TERM);
        }
    }

    /// The leader is reaped: its ID may be reused, so never signal it again.
    fn release(&mut self) {
        self.0 = None;
        self.1 = None;
    }
}

/// The Windows child wrapper already owns its Job before the child is
/// resumed. Its `start_kill` terminates every member; normal completion
/// releases the Job without kill-on-close so detached descendants survive.
#[cfg(windows)]
struct Tree;

#[cfg(windows)]
impl Tree {
    #[expect(clippy::unnecessary_wraps, reason = "shared process-tree interface")]
    fn of(_child: &ProcessChild) -> io::Result<Tree> {
        Ok(Tree)
    }

    #[expect(clippy::unused_self, reason = "shared process-tree interface")]
    fn kill(&mut self, child: &mut ProcessChild) {
        let _ = child.start_kill();
    }

    // Windows has no catchable SIGTERM: the existing Job termination owns
    // the whole tree and uses TerminateProcess/TerminateJobObject.
    fn terminate(&mut self, child: &mut ProcessChild) {
        self.kill(child);
    }

    #[expect(clippy::unused_self, reason = "shared process-tree interface")]
    fn release(&mut self) {}
}

/// Elsewhere only the direct child is killed.
#[cfg(not(any(unix, windows)))]
struct Tree;

#[cfg(not(any(unix, windows)))]
impl Tree {
    #[expect(clippy::unnecessary_wraps, reason = "shared process-tree interface")]
    fn of(_child: &Child) -> io::Result<Tree> {
        Ok(Tree)
    }

    fn kill(&mut self, child: &mut Child) {
        let _ = child.start_kill();
    }

    fn terminate(&mut self, child: &mut Child) {
        self.kill(child);
    }

    fn release(&mut self) {}
}

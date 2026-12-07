//! The Node host's private process-group/Job helper. One request arrives on
//! stdin or a private socket; EOF on the control stream cancels the child.
//! Windows assigns the suspended child to its Job before resuming it.

use std::borrow::Cow;
use std::io::{self, BufRead as _, Write as _};
use std::process::{ExitCode, Stdio};

#[cfg(windows)]
use process_wrap::tokio::JobObject;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::{ChildStdin, Command};

const MAX_BUFFER: usize = 1 << 30;

fn invalid(field: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("invalid process launcher {field}"),
    )
}

fn destination(value: &Value) -> io::Result<Option<hd_run::stdio::Destination>> {
    use hd_run::stdio::Destination;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(match value["tag"].as_str() {
        Some("Inherit") => Destination::Inherit,
        Some("Null") => Destination::Null,
        Some("Append") => Destination::Append(
            value["path"]
                .as_str()
                .ok_or_else(|| invalid("output path"))?
                .into(),
        ),
        _ => return Err(invalid("output destination")),
    }))
}

type Reader = Box<dyn AsyncRead + Unpin + Send>;

fn command(request: &Value) -> io::Result<(Command, Option<Reader>)> {
    let mut command = Command::new(
        request["program"]
            .as_str()
            .ok_or_else(|| invalid("program"))?,
    );
    for arg in request["args"].as_array().ok_or_else(|| invalid("args"))? {
        command.arg(arg.as_str().ok_or_else(|| invalid("argument"))?);
    }
    command.current_dir(request["cwd"].as_str().ok_or_else(|| invalid("cwd"))?);
    command.env_clear();
    for (key, value) in request["env"].as_object().ok_or_else(|| invalid("env"))? {
        command.env(
            key,
            value.as_str().ok_or_else(|| invalid("environment value"))?,
        );
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if request["inherit"].as_bool().unwrap_or(false) {
        command
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    }
    let stdout = destination(&request["stdout"])?;
    let merged_reader = if request["stderr"]["tag"].as_str() == Some("Stdout") {
        let merged = hd_run::stdio::merged_output(
            stdout.as_ref(),
            !request["inherit"].as_bool().unwrap_or(false),
        )?;
        command.stdout(merged.stdout).stderr(merged.stderr);
        merged.reader.map(merged_reader).transpose()?
    } else {
        if let Some(output) = stdout {
            command.stdout(output.process()?);
        }
        if let Some(output) = destination(&request["stderr"])? {
            command.stderr(output.process()?);
        }
        None
    };
    Ok((command, merged_reader))
}

// Match the native host: synchronous Windows pipe HANDLEs use Tokio's
// file adapter; Unix pipe descriptors use its nonblocking child adapter.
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

async fn feed(stdin: Option<ChildStdin>, input: &[u8]) -> io::Result<()> {
    let Some(mut stdin) = stdin else {
        return Ok(());
    };
    match stdin.write_all(input).await {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::NotConnected
            ) =>
        {
            Ok(())
        }
        result => result,
    }
}

async fn drain<R: AsyncRead + Unpin>(stream: Option<R>) -> io::Result<Vec<u8>> {
    let Some(mut stream) = stream else {
        return Ok(Vec::new());
    };
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let n = stream.read(&mut buffer).await?;
        if n == 0 {
            return Ok(output);
        }
        if output.len().saturating_add(n) > MAX_BUFFER {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "child output exceeds maxBuffer",
            ));
        }
        output.extend_from_slice(&buffer[..n]);
    }
}

async fn complete(
    child: &mut dyn ChildWrapper,
    input: &[u8],
    capture_bytes: bool,
    merged_reader: Option<Reader>,
) -> io::Result<Value> {
    let (stdin, stdout, stderr) = (
        child.stdin().take(),
        child.stdout().take(),
        child.stderr().take(),
    );
    let stdout = merged_reader.or_else(|| stdout.map(|pipe| Box::new(pipe) as Reader));
    let ((), stdout, stderr) = tokio::try_join!(feed(stdin, input), drain(stdout), drain(stderr))?;
    // Normal completion waits only for the direct child, as the native
    // host does. Detached descendants with closed pipes keep running.
    // Never start JobObject::wait here: its blocking completion-port wait
    // cannot be cancelled and could consume the abort path's notification.
    let status = child.inner_mut().wait().await?;
    let status = exit_status(status);
    // Both modes share the same spawn, pipe draining and cancellation path.
    // cost: encode each captured byte once; text alone performs UTF-8 decoding.
    Ok(if capture_bytes {
        json!({"ok": {"stdout": stdout, "stderr": stderr, "status": status}})
    } else {
        json!({"ok": {
            "stdout": String::from_utf8_lossy(&stdout),
            "stderr": String::from_utf8_lossy(&stderr),
            "status": status,
        }})
    })
}

async fn execute(
    request: &Value,
    mut cancel: tokio::sync::oneshot::Receiver<()>,
) -> io::Result<Option<Value>> {
    if cancel.try_recv().is_ok() {
        return Ok(None);
    }
    let input: Cow<'_, [u8]> = if let Some(text) = request["input"].as_str() {
        Cow::Borrowed(text.as_bytes())
    } else {
        let bytes = request["input"]
            .as_array()
            .ok_or_else(|| invalid("input"))?;
        Cow::Owned(
            bytes
                .iter()
                .map(|byte| {
                    byte.as_u64()
                        .and_then(|n| u8::try_from(n).ok())
                        .ok_or_else(|| invalid("input byte"))
                })
                .collect::<io::Result<Vec<u8>>>()?,
        )
    };
    let capture_bytes = request["capture_bytes"].as_bool().unwrap_or(false);
    let (command, merged_reader) = command(request)?;
    let mut wrapped = CommandWrap::from(command);
    #[cfg(windows)]
    wrapped.wrap(JobObject);
    #[cfg(unix)]
    wrapped.wrap(ProcessGroup::leader());
    // cost: one owned child per request; argument/environment setup is linear in their bytes.
    let mut child = hd_base::process::synchronized(|| wrapped.spawn())?;
    // Release retained merged-pipe writers before draining the reader to EOF.
    drop(wrapped);
    #[cfg(unix)]
    let _foreground = match child
        .id()
        .map(hd_run::foreground::Foreground::from_parent)
        .transpose()
    {
        Ok(guard) => guard.flatten(),
        Err(error) => {
            child.start_kill()?;
            child.wait().await?;
            return Err(error);
        }
    };
    let result = tokio::select! {
        biased;
        _ = &mut cancel => None,
        result = complete(child.as_mut(), &input, capture_bytes, merged_reader) => Some(result),
    };
    match result {
        Some(Ok(value)) => Ok(Some(value)),
        other => {
            // Assignment happened before any child instruction. A cancelled
            // pipe can now kill the whole Job without a descendant race.
            child.start_kill()?;
            child.wait().await?;
            other.transpose()
        }
    }
}

fn failure(error: &io::Error) -> Value {
    let code = match error.kind() {
        io::ErrorKind::NotFound => "ENOENT",
        io::ErrorKind::PermissionDenied => "EACCES",
        io::ErrorKind::FileTooLarge => "ENOBUFS",
        _ => "EIO",
    };
    json!({"error":{"code":code,"message":error.to_string()}})
}

pub(crate) fn run() -> ExitCode {
    // The runtime host may kill its own group during forced shutdown. Keep
    // this helper alive to observe control EOF, kill the child group and reap it.
    #[cfg(unix)]
    if rustix::process::setpgid(None, None).is_err() {
        return ExitCode::FAILURE;
    }
    if let Some(path) = std::env::args_os().nth(2) {
        return match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .and_then(|runtime| runtime.block_on(run_pipe(&path)))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let mut input = io::BufReader::new(io::stdin());
    let mut line = String::new();
    let outcome = input
        .read_line(&mut line)
        .map_err(|e| failure(&e))
        .and_then(|_| {
            serde_json::from_str::<Value>(&line).map_err(|_| failure(&invalid("request")))
        })
        .and_then(|request| {
            let (send, cancel) = tokio::sync::oneshot::channel();
            // A dedicated std thread may block on the lifetime pipe. It is
            // not a Tokio blocking task that would hold runtime shutdown.
            std::thread::spawn(move || {
                let mut control = String::new();
                let _ = input.read_line(&mut control);
                let _ = send.send(());
            });
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .and_then(|rt| rt.block_on(execute(&request, cancel)))
                .map_err(|e| failure(&e))
        });
    let value = match outcome {
        Ok(None) => return ExitCode::from(130),
        Ok(Some(value)) | Err(value) => value,
    };
    let mut output = io::stdout().lock();
    if serde_json::to_writer(&mut output, &value).is_err()
        || output.write_all(b"\n").is_err()
        || output.flush().is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

// The Node worker keeps this duplex pipe separate from inherited fd 0/1/2.
// Overlapped I/O permits the lifetime read and result write concurrently.
async fn run_pipe(path: &std::ffi::OsStr) -> io::Result<()> {
    use tokio::io::AsyncBufReadExt as _;
    #[cfg(windows)]
    let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(path)?;
    #[cfg(unix)]
    let pipe = tokio::net::UnixStream::connect(std::path::Path::new(path)).await?;
    let (reader, mut writer) = tokio::io::split(pipe);
    let mut reader = tokio::io::BufReader::new(reader);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let request = serde_json::from_str::<Value>(&line).map_err(|_| invalid("request"))?;
    let (send, cancel) = tokio::sync::oneshot::channel();
    // cost: one lifetime-read future per helper, with no polling or extra thread.
    tokio::spawn(async move {
        let mut control = String::new();
        let _ = reader.read_line(&mut control).await;
        let _ = send.send(());
    });
    let value = match Box::pin(execute(&request, cancel)).await {
        Ok(Some(value)) => value,
        Ok(None) => return Ok(()),
        Err(error) => failure(&error),
    };
    let mut reply = serde_json::to_vec(&value)?;
    reply.push(b'\n');
    writer.write_all(&reply).await?;
    writer.shutdown().await
}

fn exit_status(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
    }
    #[cfg(not(unix))]
    status.code().unwrap_or(1)
}

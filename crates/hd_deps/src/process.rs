//! Runs a program for the package stage, which runs only `git`, within a time
//! limit.

use std::io::{ErrorKind, Read, Write as _};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long to wait for a finished (or killed) program's output after it
/// ends: a process it left behind may still hold the pipes.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Why a program gave no output.
pub(crate) enum Failed {
    NotFound,
    TimedOut,
    Other(String),
}

/// A pipe of a child, read on its own thread into a buffer the caller can
/// take at any time.
struct Pipe {
    buffer: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

impl Pipe {
    fn drain(mut source: impl Read + Send + 'static) -> Pipe {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&buffer);
        let (sender, done) = mpsc::channel();
        // cost: one thread per output pipe of a git command.
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match source.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => shared
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = sender.send(());
        });
        Pipe { buffer, done }
    }

    /// What the pipe held when it closed, or by `deadline`.
    fn finish(self, deadline: Instant) -> Vec<u8> {
        let _ = self
            .done
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.buffer.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Runs `command` to its end within `limit`, feeding it `input`. One that
/// runs longer is killed and reaped, so no step of a fetch can hang.
pub(crate) fn run_bounded(
    mut command: Command,
    limit: Duration,
    input: Vec<u8>,
) -> Result<Output, Failed> {
    command
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: one child start with O(argv/environment bytes) setup.
    let mut child =
        hd_base::process::synchronized(|| command.spawn()).map_err(|e| match e.kind() {
            ErrorKind::NotFound => Failed::NotFound,
            _ => Failed::Other(e.to_string()),
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        // Ends, closing the pipe, when the input is written or the program
        // is gone.
        // cost: one thread per git command that takes input.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failed::Other("it has no output pipes".to_owned()));
    };
    let (stdout, stderr) = (Pipe::drain(stdout), Pipe::drain(stderr));
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => break None,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failed::Other(format!("waiting for it failed: {e}")));
            }
        }
    };
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let grace = Instant::now() + DRAIN_GRACE;
    let (stdout, stderr) = (stdout.finish(grace), stderr.finish(grace));
    let status = status.ok_or(Failed::TimedOut)?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::{Failed, run_bounded};
    use std::process::{Command, Output};
    use std::time::{Duration, Instant};

    fn shell(script: &str, seconds: u64, input: &[u8]) -> Result<Output, Failed> {
        // cost: one process per call of a test.
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        run_bounded(command, Duration::from_secs(seconds), input.to_vec())
    }

    #[test]
    fn a_command_that_outlives_its_limit_is_killed() {
        let start = Instant::now();
        assert!(matches!(shell("sleep 30", 1, b""), Err(Failed::TimedOut)));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_left_behind_process_does_not_hold_the_output() {
        let start = Instant::now();
        let output = shell("sleep 30 >&2 & echo done", 20, b"");
        assert!(output.is_ok_and(|o| o.stdout == b"done\n"));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn input_reaches_the_command_and_none_ends_it() {
        assert!(shell("cat", 20, b"abc\n").is_ok_and(|o| o.stdout == b"abc\n"));
        assert!(shell("cat", 20, b"").is_ok_and(|o| o.stdout.is_empty()));
    }

    #[test]
    fn a_program_that_is_not_there_is_told_apart() {
        // cost: one failed start in a test.
        let none = Command::new("hd-no-such-program");
        let ran = run_bounded(none, Duration::from_secs(20), Vec::new());
        assert!(matches!(ran, Err(Failed::NotFound)));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod pipe_race_tests;

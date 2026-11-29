use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tokio::sync::oneshot;

use super::native::{destinations, failed, resolve_dir, validate};
use crate::Shared;
use crate::abi::{Command, ProcessError, ProcessOutput};
use crate::codec::{Dec, Enc, Wire, encode};
use crate::host::{Host, HostIo};
use crate::runtime::reactor::Done;
use crate::test_engine::TestEnvironment;
use hd_run::{Grants, Instance, Outcome};

/// `Process.run!` of a named test child: refused at once, or running.
pub enum Start {
    /// The grant, the name or the thread refused: the encoded result.
    Ready(Enc),
    /// The child runs on its own thread.
    Run(ChildRun),
    /// A named child whose selected engine runs in a separate process.
    Process(Box<super::native::Request>),
}

/// A child instance running on its own big-stack thread. A child needs the
/// stack of a test engine's thread, which a tokio task does not have, so
/// the thread delivers its result to a task that waits for it.
pub struct ChildRun {
    /// Set to interrupt the child: its host checks it at every host call,
    /// in its waits and at epoch ticks, so the thread ends promptly.
    stop: Arc<AtomicBool>,
    result: oneshot::Receiver<Done>,
}

/// Interrupts the child when the waiting task ends, finished or aborted.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl ChildRun {
    /// The task: waits for the child's result. Aborting it drops the wait,
    /// which interrupts the child, and its late result goes nowhere.
    pub async fn wait(self) -> Done {
        let _stop = StopOnDrop(self.stop);
        match self.result.await {
            Ok(done) => done,
            Err(_) => Done::Child(Some(failed(ProcessError::Other {
                message: "the test child thread panicked".into(),
            }))),
        }
    }

    #[cfg(feature = "testing")]
    #[must_use]
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }
}

/// The result for a child that could not run.
pub(crate) fn not_run(error: &str) -> Enc {
    failed(ProcessError::Other {
        message: format!("cannot run the test child: {error}"),
    })
}

/// `run.start` of a test case's child: the grant and the name are checked
/// here, and an accepted child starts on its thread.
pub fn start(
    bytes: &[u8],
    grants: &Grants,
    environment: &TestEnvironment,
    env_overlay: &[(String, String)],
    deadline: Option<Instant>,
    inherit: bool,
) -> wasmtime::Result<Start> {
    let call = Command::dec(&mut Dec::new(bytes))?;
    if !grants.covers_name("Process", &call.program) {
        return Ok(Start::Ready(failed(ProcessError::NotGranted)));
    }
    let Some(child) = environment
        .children
        .iter()
        .find(|child| child.name == call.program)
    else {
        return Ok(Start::Ready(failed(ProcessError::NotFound {
            program: call.program,
        })));
    };
    if let Some(message) = validate(&call) {
        return Ok(Start::Ready(failed(ProcessError::Other { message })));
    }
    let cwd = match resolve_dir(&call, Some(&environment.cwd)) {
        Ok(dir) => dir.unwrap_or_else(|| environment.cwd.clone()),
        Err(message) => return Ok(Start::Ready(failed(ProcessError::Other { message }))),
    };
    let (stdout, stderr) = match destinations(&call, grants, Some(&environment.cwd)) {
        Ok(streams) => streams,
        Err(error) => return Ok(Start::Ready(failed(error))),
    };
    let mut overlay = env_overlay.to_vec();
    overlay.extend(call.env);
    let (name, args, input) = (call.program, call.args, call.stdin.into_bytes());
    let (engine, module, child_grants, c) = match &child.code {
        crate::test_engine::engine::NamedCode::Native {
            engine,
            module,
            grants,
            c,
        } => (
            Arc::clone(engine),
            Arc::clone(module),
            grants.clone(),
            Arc::clone(c),
        ),
        crate::test_engine::engine::NamedCode::Command {
            program,
            args: prefix,
        } => {
            let mut arguments = prefix.clone();
            arguments.extend(args);
            return Ok(Start::Process(Box::new(super::native::Request {
                stdout,
                stderr,
                inherit,
                name,
                program: program.clone().into(),
                argv: arguments,
                input,
                env: overlay,
                cwd: Some(cwd),
            })));
        }
    };
    let stop = Arc::new(AtomicBool::new(false));
    let (sender, result) = oneshot::channel();
    let interrupt = Arc::clone(&stop);
    let spawned = std::thread::Builder::new()
        .name("hd-test-process".into())
        .stack_size(crate::thread_stack(&engine.config))
        .spawn(move || {
            let ran = run(
                &engine,
                &module,
                ChildInput {
                    stdout,
                    stderr,
                    inherit,
                    name,
                    args,
                    input,
                    cwd,
                    env: overlay,
                    grants: child_grants,
                    c,
                },
                deadline,
                interrupt,
            );
            // The waiting task may be gone: its abort dropped the result.
            let _ = sender.send(ran);
        });
    match spawned {
        Ok(_) => Ok(Start::Run(ChildRun { stop, result })),
        Err(error) => Ok(Start::Ready(not_run(&error.to_string()))),
    }
}

struct ChildInput {
    stdout: Option<hd_run::stdio::Destination>,
    stderr: Option<hd_run::stdio::Destination>,
    inherit: bool,
    name: String,
    args: Vec<String>,
    input: Vec<u8>,
    cwd: std::path::PathBuf,
    /// The pairs the command added to the environment, after the parent's.
    env: Vec<(String, String)>,
    grants: Grants,
    /// The libraries of the child's C-bound root traits.
    c: Arc<[crate::native::c::Library]>,
}

/// Runs the child to its end on the current thread: its encoded result, or
/// `None` when the deadline had passed (the time-limit trap). `interrupt`
/// stops it: its host checks the flag at every host call, in its waits and
/// at epoch ticks.
fn run(
    engine: &crate::WasmtimeEngine,
    module: &crate::Module,
    child: ChildInput,
    deadline: Option<Instant>,
    interrupt: Arc<AtomicBool>,
) -> Done {
    let out = Shared::default();
    let err = Shared::default();
    let name = child.name;
    let streams = || -> std::io::Result<_> {
        let stdout = match &child.stdout {
            Some(destination) => destination.writer(false)?,
            None if child.inherit => Box::new(std::io::stdout()) as Box<dyn std::io::Write + Send>,
            None => Box::new(out.clone()),
        };
        let stderr = match &child.stderr {
            Some(destination) => destination.writer(true)?,
            None if child.inherit => Box::new(std::io::stderr()) as Box<dyn std::io::Write + Send>,
            None => Box::new(err.clone()),
        };
        Ok((stdout, stderr))
    };
    let (stdout, stderr) = match streams() {
        Ok(streams) => streams,
        Err(error) => {
            return Done::Child(Some(failed(ProcessError::Other {
                message: error.to_string(),
            })));
        }
    };
    let result = {
        let mut host = Host::new(
            HostIo {
                out: stdout,
                err: stderr,
                input: if child.inherit {
                    Some(Box::new(std::io::BufReader::new(std::io::stdin())))
                } else {
                    Some(Box::new(Cursor::new(child.input)))
                },
            },
            child.args,
            name.clone(),
            child.grants,
            None,
        );
        host.env_overlay = child.env;
        host.c_libraries = child.c;
        host.environment = Some(TestEnvironment {
            cwd: child.cwd,
            program: name.clone(),
            children: Vec::new(),
        });
        // A named child uses the ordinary Process provider, not test names.
        host.set_deadline(deadline);
        host.interrupt = Some(interrupt);
        match engine
            .instantiate_host(module, host)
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
        return Done::Child(None);
    }
    let ran = |status| {
        Ok(ProcessOutput {
            stdout: String::from_utf8_lossy(&out.take()).into_owned(),
            stderr: String::from_utf8_lossy(&err.take()).into_owned(),
            status,
            signal: None,
            program: name.clone(),
        })
    };
    let encoded = encode(&match result {
        Ok(Outcome::Exit(status)) => ran(i32::from(status)),
        Ok(Outcome::Panic(_)) => ran(3),
        Ok(Outcome::Internal(message)) | Err(message) => Err(ProcessError::Other { message }),
    });
    Done::Child(Some(encoded))
}

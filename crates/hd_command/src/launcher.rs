//! Runs the program `hd` (`selfhost/src/bin/hd_native.hd`), which has the commands
//! and the compiler (#3384), as `hd run` runs a program on hd's own engine in this
//! process. It answers the program's one host trait,
//! `host.Launcher`, and decides nothing else.
//!
//! The trait is this toolchain's version and thread count, the compiler
//! (`crate::asked`), lock files, and workers, more instances of the program,
//! which std has one of. The program asks through native bindings (`native.rs`).
//!
//! cost: a command, the start of the program: one mapped image, made once per
//! `hd` and cache; for each worker that a command asks for, one thread and one
//! instance.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};
use std::process::ExitCode;
use std::sync::Arc;

use hd_host::LockFile;
use hd_host_abi::schema::Contract;
use hd_run::{Grants, HostSetup, Limits, RunEnd};

use crate::asked::run::Next;
use crate::repl::Desk;
use crate::{HD_FAILURE, fail};

mod native;
pub(crate) mod symbols;

/// Runs the command line `args` as the program does.
pub(crate) fn command(args: &[OsString]) -> ExitCode {
    // An argument that is no Unicode names no file that a text can.
    let args = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match run(args) {
        // The program has made the user's program ready, and that runs last.
        Ok((_, Some(next))) => next.run(),
        // `hd` itself failed (`cli.exit.hd-failure`).
        Ok((end @ RunEnd::Panic { .. }, _)) => {
            let _ = end.report(|text| eprint!("{text}"));
            ExitCode::from(HD_FAILURE)
        }
        Ok((end, _)) => end
            .report(|text| eprint!("{text}"))
            .map_or_else(|error| fail(&error), ExitCode::from),
        Err(error) => fail(&error),
    }
}

fn run(args: Vec<String>) -> Result<(RunEnd, Option<Next>), String> {
    if args.first().is_some_and(|a| a == "clean") && args.iter().any(|a| a == "--cache") {
        crate::selfhost::keep_apart();
    }
    run_on_engine(args)
}

/// Starts the program `hd` once more, for what `word` says: `--epilogue`, how the
/// user's program ended (`selfhost/src/command/epilogue.hd`), or `--symbols`; its
/// status.
pub(crate) fn again(word: &str) -> Result<u8, String> {
    let (end, _) = run_on_engine(vec![word.to_owned()])?;
    end.report(|text| eprint!("{text}"))
}

/// The host of a program with `contract`. It is `hd`, whose own authority is
/// the user's.
fn setup(contract: &Contract, args: Vec<String>) -> HostSetup {
    let consent = contract
        .interfaces
        .iter()
        .flat_map(|i| &i.selectors)
        .map(|selector| (selector.clone(), true))
        .collect();
    HostSetup {
        grants: Grants::with_consent(consent),
        limits: Limits::default(),
        args,
        program: "hd".to_owned(),
    }
}

fn run_on_engine(args: Vec<String>) -> Result<(RunEnd, Option<Next>), String> {
    let image = crate::selfhost::program_image()?;
    let native = hd_run::artifact::Native::open(&image)?;
    let contract = hd_host_abi::schema::from_wasm(&native.metadata)?.unwrap_or_default();
    let host = setup(&contract, args);
    let io = hd_host::HostIo::process();
    let end = native::command(native, &contract, &host, io, &Arc::default())?;
    Ok((end, crate::asked::run::next()))
}

/// What the program asks of the launcher or of one of its lock files. An
/// answer is one [`Value`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Version,
    DefaultJobs,
    Releases,
    Target,
    Engines,
    Compile(Vec<u8>),
    Prompt(Vec<u8>),
    LockFile(String),
    ExistingLockFile(String),
    Lock(bool),
    TryLock(bool),
    Unlock,
    Read,
    Write(Vec<u8>),
    Dispose,
}

/// What it gets.
enum Value {
    Nothing(()),
    Bool(bool),
    Count(usize),
    Text(String),
    Known(Option<String>),
    Bytes(Vec<u8>),
    File(Held),
    Maybe(Option<Held>),
}

type Answered = Result<Value, String>;

/// An answer that is there, or one to wait for on a thread of its own, so
/// that the program's other tasks run on.
enum Answer {
    Now(Answered),
    Later(Box<dyn FnOnce() -> Answered + Send>),
    /// One that the thread which has it gives ([`crate::asked::Dispatch::When`]).
    When(Box<dyn FnOnce(Reply)>),
}

/// Gives the program an answer.
type Reply = Box<dyn FnOnce(Answered) + Send>;

/// An open lock file; none once the program has disposed of it.
struct Held(Option<Arc<LockFile>>);

impl Answer {
    /// Waits on a thread of its own, and gives `reply` the answer. The
    /// compiler may run there, so it has a pool worker's stack.
    fn later(
        wait: Box<dyn FnOnce() -> Answered + Send>,
        reply: impl FnOnce(Answered) + Send + 'static,
    ) {
        let thread = std::thread::Builder::new().stack_size(crate::WORKER_STACK);
        // Where no thread starts, `reply` is dropped, and the call fails.
        // cost: one thread for each wait on another process or on the compiler.
        let _ = thread.spawn(move || reply(wait()));
    }
}

/// The launcher's own answer, to a program whose REPL is at `desk`.
fn launcher(asked: Asked, desk: &Arc<Desk>) -> Answer {
    let desk = Arc::clone(desk);
    match asked {
        Asked::Compile(job) => match crate::asked::dispatch(job, desk) {
            crate::asked::Dispatch::Now(answer) => Answer::Now(answer.map(Value::Bytes)),
            crate::asked::Dispatch::Later(wait) => {
                Answer::Later(Box::new(move || wait().map(Value::Bytes)))
            }
            crate::asked::Dispatch::When(ask) => Answer::When(Box::new(move |reply| {
                ask(Box::new(move |answer| reply(answer.map(Value::Bytes))));
            })),
        },
        Asked::Prompt(said) => Answer::Later(Box::new(move || desk.prompt(said).map(Value::Bytes))),
        asked => Answer::Now(told(&asked)),
    }
}

fn told(asked: &Asked) -> Answered {
    let (path, create) = match asked {
        Asked::Version => return Ok(Value::Text(crate::TOOLCHAIN.to_owned())),
        Asked::DefaultJobs => return Ok(Value::Count(crate::default_jobs())),
        Asked::Releases => return Ok(Value::Text(releases())),
        Asked::Target => {
            let target = Some(crate::node::TARGET_TRIPLE.to_owned());
            return Ok(Value::Known(target));
        }
        Asked::Engines => return Ok(Value::Text(crate::engine::EngineKind::offered())),
        Asked::LockFile(path) => (path, true),
        Asked::ExistingLockFile(path) => (path, false),
        other => return Err(format!("the launcher has no {other:?}")),
    };
    let opened = File::options()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .open(path);
    match opened {
        Ok(file) => {
            let held = Held(Some(Arc::new(file.into())));
            Ok(if create {
                Value::File(held)
            } else {
                Value::Maybe(Some(held))
            })
        }
        Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Maybe(None)),
        Err(e) => Err(format!("{path}: {e}")),
    }
}

/// Where the releases of GitHub's repositories are.
pub(crate) const RELEASES: &str = "https://github.com/";

/// The same, or a test's own server in a test build.
pub(crate) fn releases() -> String {
    #[cfg(feature = "testing")]
    if let Ok(base) = std::env::var("HD_TEST_NATIVE_RELEASE_BASE") {
        return format!("{}/", base.trim_end_matches('/'));
    }
    RELEASES.to_owned()
}

impl Held {
    fn answer(&mut self, asked: Asked) -> Answer {
        let Some(file) = &self.0 else {
            return Answer::Now(match asked {
                Asked::Dispose => Ok(Value::Nothing(())),
                _ => Err("the lock file is closed".to_owned()),
            });
        };
        let done = |result: std::io::Result<Value>| result.map_err(|e| e.to_string());
        Answer::Now(match asked {
            Asked::Lock(shared) => match took(file, shared) {
                Ok(true) => Ok(Value::Nothing(())),
                Ok(false) => {
                    let file = Arc::clone(file);
                    return Answer::Later(Box::new(move || {
                        let locked = if shared {
                            file.lock_shared()
                        } else {
                            file.lock()
                        };
                        done(locked.map(Value::Nothing))
                    }));
                }
                Err(e) => done(Err(e)),
            },
            Asked::TryLock(shared) => done(took(file, shared).map(Value::Bool)),
            Asked::Unlock => done(file.unlock().map(Value::Nothing)),
            Asked::Read => done(read(file).map(Value::Bytes)),
            Asked::Write(bytes) => done(write(file, &bytes).map(Value::Nothing)),
            Asked::Dispose => {
                // A wait for the lock on another thread keeps the file open
                // until it ends, and then the lock goes with the file.
                let _ = file.unlock();
                self.0 = None;
                Ok(Value::Nothing(()))
            }
            other => Err(format!("a lock file has no {other:?}")),
        })
    }
}

/// Takes the lock if nobody is in its way.
fn took(file: &LockFile, shared: bool) -> std::io::Result<bool> {
    let taken = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    match taken {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn read(mut file: &File) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.rewind()?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write(mut file: &File, bytes: &[u8]) -> std::io::Result<()> {
    file.set_len(0)?;
    file.rewind()?;
    file.write_all(bytes)
}

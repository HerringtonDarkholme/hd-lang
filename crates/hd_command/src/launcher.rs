//! Runs the program `hd` (`selfhost/src/bin/hd.hd`), which has the commands
//! that are written in hd (#3384), as `hd run` runs a program: on Wasmtime in
//! this process, or on Node where this build has no Wasmtime. It answers the
//! program's one host trait, `host.Launcher`, and decides nothing else.
//!
//! The trait is this toolchain's version and thread count, the compiler
//! (`crate::asked`), lock files, and workers, more instances of the program,
//! which std has one of.
//! Both engines ask [`Asked`]: Wasmtime through native bindings
//! (`native.rs`), Node through `hd --launcher`, a process that answers JSON
//! lines ([`serve`]) and holds the program's locks.
//!
//! cost: a command, the start of the program: on Wasmtime one mapped image,
//! made once per `hd` and cache; on Node one process, and one more for a
//! command that locks a file; for each worker that a command asks for, one
//! thread and one instance.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead as _, Read as _, Seek as _, Write as _};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};

use hd_cache::LockFile;
use hd_host_abi::schema::Contract;
use hd_run::{Consent, GrantValue, Grants, HostSetup, Limits, RunEnd};

use crate::asked::run::Next;
use crate::repl::Desk;
use crate::{HD_FAILURE, disk, fail};

#[cfg(feature = "wasmtime")]
mod native;

/// The commands that are still in Rust. The program has every other one.
pub(crate) const IN_RUST: [&str; 3] = ["--version", "fix", "test"];

/// Runs the program with the words `args` and its standard streams on `io`, in
/// a unit test of its REPL, which is at `desk`.
#[cfg(all(test, feature = "wasmtime"))]
pub(crate) fn command_at(
    args: &[&str],
    io: hd_run_wasmtime::HostIo,
    desk: &Arc<Desk>,
) -> Result<RunEnd, String> {
    let contract = hd_host_abi::schema::from_wasm(hd_stages::HD)?.unwrap_or_default();
    let args = args.iter().map(|a| (*a).to_owned()).collect();
    let image = crate::selfhost::program_image()?;
    native::command(&image, &contract, &setup(&contract, args), io, desk)
}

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
    let contract = hd_host_abi::schema::from_wasm(hd_stages::HD)?.unwrap_or_default();
    run_on_engine(&contract, &setup(&contract, args))
}

/// The host of a program with `contract`. It is `hd`, whose own authority is
/// the user's.
fn setup(contract: &Contract, args: Vec<String>) -> HostSetup {
    let consents: Vec<(String, GrantValue)> = contract
        .interfaces
        .iter()
        .flat_map(|i| &i.selectors)
        .map(|selector| (selector.clone(), GrantValue::All))
        .collect();
    HostSetup {
        grants: Grants::with_consent(Consent::new(&consents, &[])),
        limits: Limits::default(),
        args,
        program: "hd".to_owned(),
    }
}

#[cfg(feature = "wasmtime")]
fn run_on_engine(contract: &Contract, host: &HostSetup) -> Result<(RunEnd, Option<Next>), String> {
    let image = crate::selfhost::program_image()?;
    let io = hd_run_wasmtime::HostIo::process();
    let end = native::command(&image, contract, host, io, &Arc::default())?;
    Ok((end, crate::asked::run::next()))
}

#[cfg(not(feature = "wasmtime"))]
fn run_on_engine(contract: &Contract, host: &HostSetup) -> Result<(RunEnd, Option<Next>), String> {
    let root = contract
        .interfaces
        .iter()
        .find(|i| !i.handle)
        .ok_or("the program `hd` has no host trait")?;
    let glue = crate::selfhost::program_glue()?;
    // What the user's program is, which `hd --launcher` writes.
    let handed = std::env::temp_dir().join(format!("hd-next-{}", std::process::id()));
    let end = crate::node::run_program(hd_stages::HD, host, root, &glue, &handed)?;
    Ok((end, crate::asked::run::Handed::next(&handed)?))
}

/// What the program asks of the launcher or of one of its lock files. An
/// answer is one [`Value`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Asked {
    Version,
    DefaultJobs,
    Releases,
    Target,
    DefaultEngine,
    Compile(Vec<u8>),
    #[cfg(feature = "wasmtime")]
    Prompt(Vec<u8>),
    Granted {
        members: Vec<String>,
        edited: Option<(String, String)>,
    },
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
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Value<F = Held> {
    Nothing(()),
    Bool(bool),
    Count(usize),
    Text(String),
    Known(Option<String>),
    Bytes(Vec<u8>),
    File(F),
    Maybe(Option<F>),
}

type Answered = Result<Value, String>;

/// An answer that is there, or one to wait for on a thread of its own, so
/// that the program's other tasks run on.
enum Answer {
    Now(Answered),
    Later(Box<dyn FnOnce() -> Answered + Send>),
}

/// An open lock file; none once the program has disposed of it.
struct Held(Option<Arc<LockFile>>);

impl Answer {
    /// Waits on a thread of its own, and gives `reply` the answer. The
    /// compiler may run there, so it has a pool worker's stack.
    fn later(
        wait: Box<dyn FnOnce() -> Answered + Send>,
        reply: impl FnOnce(Answered) + Send + 'static,
    ) {
        let thread = std::thread::Builder::new().stack_size(hd_sched::pool::WORKER_STACK);
        // Where no thread starts, `reply` is dropped, and the call fails.
        // cost: one thread for each wait on another process or on the compiler.
        let _ = thread.spawn(move || reply(wait()));
    }
}

/// The launcher's own answer, to a program whose REPL is at `desk`.
fn launcher(asked: Asked, desk: &Arc<Desk>) -> Answer {
    let desk = Arc::clone(desk);
    match asked {
        Asked::Compile(job) => Answer::Later(Box::new(move || {
            crate::asked::answer(&job, &desk).map(Value::Bytes)
        })),
        #[cfg(feature = "wasmtime")]
        Asked::Prompt(said) => Answer::Later(Box::new(move || desk.prompt(said).map(Value::Bytes))),
        Asked::Granted { members, edited } => {
            Answer::Later(Box::new(move || granted(&members, edited.as_ref())))
        }
        asked => Answer::Now(told(&asked)),
    }
}

/// The C libraries that the packages in `members` grant, as `host.hd` says.
#[cfg(feature = "wasmtime")]
fn granted(members: &[String], edited: Option<&(String, String)>) -> Answered {
    crate::selfhost::install()?;
    let edited = edited.map(|(directory, text)| hd_deps::Edits { directory, text });
    crate::native_fetch::granted_by(members, edited).map(Value::Bytes)
}

/// A build that runs programs on Node loads no C library.
#[cfg(not(feature = "wasmtime"))]
fn granted(_: &[String], _: Option<&(String, String)>) -> Answered {
    Err("this build of hd loads no C library".to_owned())
}

fn told(asked: &Asked) -> Answered {
    let (path, create) = match asked {
        Asked::Version => return Ok(Value::Text(disk::TOOLCHAIN.to_owned())),
        Asked::DefaultJobs => return Ok(Value::Count(crate::default_jobs())),
        Asked::Releases => return Ok(Value::Text(releases())),
        Asked::Target => {
            let target = cfg!(feature = "wasmtime").then(|| crate::node::TARGET_TRIPLE.to_owned());
            return Ok(Value::Known(target));
        }
        Asked::DefaultEngine => {
            let name = match crate::engine::EngineKind::default() {
                crate::engine::EngineKind::Node => "node",
                crate::engine::EngineKind::Wasmtime => "wasmtime",
            };
            return Ok(Value::Text(name.to_owned()));
        }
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

/// A line that [`serve`] reads: what is asked, and of which of the files
/// that it opened, if of one.
#[derive(serde::Deserialize)]
struct Request {
    id: u64,
    file: Option<usize>,
    ask: Asked,
}

/// The line that answers the request `id`.
#[derive(serde::Serialize)]
struct Reply {
    id: u64,
    #[serde(flatten)]
    said: Said,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    Value(Value<usize>),
    Error(String),
}

/// `hd --launcher`: answers the requests of `host/launcher.ts`, a JSON line
/// each, until they end. A wait takes a thread, and its answer comes when it
/// ends.
///
/// With `--cache-warned` the command has said already that its cache cannot
/// be written. The flag before that is the file for what the command runs
/// last.
pub(crate) fn serve(mut flags: impl Iterator<Item = OsString>) -> ExitCode {
    if let Some(file) = flags.next() {
        crate::asked::run::hand_over(file.into());
    }
    if flags.any(|flag| flag == "--cache-warned") {
        crate::CACHE_WARNED.call_once(|| {});
    }
    crate::selfhost::install_packages();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let reply = |out: &Mutex<std::io::Stdout>, id, said| {
        let line = serde_json::to_string(&Reply { id, said }).unwrap_or_default();
        let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
        // A program that has ended reads no answer.
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    };
    let mut files: Vec<Held> = Vec::new();
    let desk = Arc::new(Desk::default());
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => return fail(&format!("hd --launcher: {error}")),
        };
        let id = request.id;
        let answer = match request.file {
            None => launcher(request.ask, &desk),
            Some(file) => match files.get_mut(file) {
                Some(held) => held.answer(request.ask),
                None => Answer::Now(Err(format!("there is no lock file {file}"))),
            },
        };
        match answer {
            Answer::Now(answered) => {
                let said = said(answered, &mut |held| {
                    files.push(held);
                    files.len() - 1
                });
                reply(&out, id, said);
            }
            Answer::Later(wait) => {
                let out = Arc::clone(&out);
                Answer::later(wait, move |answered| {
                    reply(&out, id, said(answered, &mut |_| usize::MAX));
                });
            }
        }
    }
    ExitCode::SUCCESS
}

/// `answered` as a line has it, where `number` gives a file's number.
fn said(answered: Answered, number: &mut dyn FnMut(Held) -> usize) -> Said {
    match answered {
        Ok(Value::File(file)) => Said::Value(Value::File(number(file))),
        Ok(Value::Maybe(file)) => Said::Value(Value::Maybe(file.map(number))),
        Ok(Value::Nothing(())) => Said::Value(Value::Nothing(())),
        Ok(Value::Bool(value)) => Said::Value(Value::Bool(value)),
        Ok(Value::Count(count)) => Said::Value(Value::Count(count)),
        Ok(Value::Text(text)) => Said::Value(Value::Text(text)),
        Ok(Value::Known(text)) => Said::Value(Value::Known(text)),
        Ok(Value::Bytes(bytes)) => Said::Value(Value::Bytes(bytes)),
        Err(error) => Said::Error(error),
    }
}

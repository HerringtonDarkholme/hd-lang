//! The launcher's trait as native bindings of the program `hd`, for
//! hd's own engine in this process.

use std::any::Any;
use std::sync::{Arc, Mutex, PoisonError};

use hd_host::HostIo;
use hd_host::native::wire::{self, Decoder, Encoder};
use hd_host::native::{
    self, Bindings, Borrowed, Dispatched, Failure, Handles, HostError, HostResult, NativeCall,
    PendingCall, pending,
};
use hd_host_abi::schema::{Contract, Interface};
use hd_run::{HostSetup, RunEnd};

use crate::repl::Desk;

use super::{Answer, Answered, Asked, Held, Reply, Value, launcher};

mod crew;
use crew::Role;

/// The program's two traits as its module has them: which of their methods
/// it calls, by index.
struct Traits {
    launcher: Vec<String>,
    lock_file: Vec<String>,
    /// The index of the lock file's trait among the module's.
    handle: u32,
}

struct Launcher(Arc<Traits>, Role, Arc<Desk>);

struct File {
    held: Held,
    traits: Arc<Traits>,
}

/// The program, for each of its instances.
struct Program {
    native: hd_run::artifact::Native,
    contract: Contract,
    traits: Arc<Traits>,
    /// The launcher's trait, as a binding names it.
    encoded: &'static [u8],
    identity: &'static str,
    module: &'static str,
}

/// Runs the program's open image `native`, whose module has `contract`, to its
/// end, with its standard streams on `io` and its REPL at `desk`.
pub(super) fn command(
    native: hd_run::artifact::Native,
    contract: &Contract,
    host: &HostSetup,
    io: HostIo,
    desk: &Arc<Desk>,
) -> Result<RunEnd, String> {
    let program = Arc::new(program(native, contract)?);
    let role = Role::Command {
        program: Arc::clone(&program),
        workers: crew::Workers::default(),
    };
    run(&program, host, io, role, desk)
}

fn program(native: hd_run::artifact::Native, contract: &Contract) -> Result<Program, String> {
    let (at, root) = contract
        .interfaces
        .iter()
        .enumerate()
        .find(|(_, i)| !i.handle)
        .ok_or("the program `hd` has no host trait")?;
    let other = contract.interfaces.iter().position(|i| i.handle);
    if contract.interfaces.len() > 1 + usize::from(other.is_some()) {
        return Err("the program `hd` has a host trait that its launcher does not know".into());
    }
    let methods = |at: Option<usize>| -> Vec<String> {
        let interface: Option<&Interface> = at.and_then(|at| contract.interfaces.get(at));
        interface.map_or_else(Vec::new, |i| {
            i.methods.iter().map(|m| m.member.clone()).collect()
        })
    };
    let traits = Arc::new(Traits {
        launcher: methods(Some(at)),
        lock_file: methods(other),
        handle: other.and_then(|at| u32::try_from(at).ok()).unwrap_or(0),
    });
    Ok(Program {
        native,
        contract: contract.clone(),
        traits,
        // Kept for the process, which runs one command.
        encoded: Box::leak(contract.encode().into_boxed_slice()),
        identity: Box::leak(root.identity.to_string().into_boxed_str()),
        module: Box::leak(root.module.clone().into_boxed_str()),
    })
}

/// Runs one instance of `program`, which is `role`.
#[allow(unsafe_code)]
fn run(
    program: &Program,
    host: &HostSetup,
    io: HostIo,
    role: Role,
    desk: &Arc<Desk>,
) -> Result<RunEnd, String> {
    let role = Mutex::new(Some(role));
    let bindings = || {
        let mut bindings = Bindings::new(program.encoded);
        let mut role = role.lock().unwrap_or_else(PoisonError::into_inner);
        // ruled out: a run makes its bindings once.
        if let Some(role) = role.take() {
            let provider = Box::new(Launcher(
                Arc::clone(&program.traits),
                role,
                Arc::clone(desk),
            ));
            bindings.register_dispatch(program.identity, program.module, provider, ask_launcher);
        }
        bindings
    };
    let options = hd_host::RunOptions {
        bindings: Some(&bindings),
        of_hd: true,
        // The other threads of a command may wait for what this one had to do.
        ends_with_thread: Some(crate::HD_FAILURE),
        ..Default::default()
    };
    // SAFETY: the image is this `hd`'s own, which it made in its cache and
    // no writer changes in place (`selfhost::program_image`).
    unsafe { hd_host::run_native(&program.native, host, io, &options) }
}

/// What `send` and `next` give.
#[expect(clippy::unnecessary_wraps, reason = "a codec of `native::Encode`")]
fn encode_frame(frame: Option<Vec<u8>>, handles: &mut Handles) -> HostResult<Vec<u8>> {
    let mut out = Encoder::new(handles);
    out.tag(usize::from(frame.is_some()));
    if let Some(frame) = frame {
        out.bytes(&frame);
    }
    Ok(out.into_bytes())
}

/// The method `at` of `methods`, asked with the encoded `args`.
fn asked(methods: &[String], at: usize, args: &[u8]) -> Result<Asked, Failure> {
    let name = methods.get(at).ok_or_else(|| wire::unknown_method(at))?;
    let decoded = |read: fn(&mut Decoder<'_>) -> HostResult<Asked>| -> HostResult<Asked> {
        let mut decoder = Decoder::new(args);
        let asked = read(&mut decoder)?;
        decoder.finish()?;
        Ok(asked)
    };
    Ok(match name.as_str() {
        "version" => Asked::Version,
        "default_jobs" => Asked::DefaultJobs,
        "releases" => Asked::Releases,
        "target" => Asked::Target,
        "engines" => Asked::Engines,
        "compile" => decoded(|d| Ok(Asked::Compile(d.bytes()?)))?,
        "prompt" => decoded(|d| Ok(Asked::Prompt(d.bytes()?)))?,
        "lock_file" => Asked::LockFile(wire::text(args)),
        "existing_lock_file" => Asked::ExistingLockFile(wire::text(args)),
        "lock" => decoded(|d| Ok(Asked::Lock(d.bool()?)))?,
        "try_lock" => decoded(|d| Ok(Asked::TryLock(d.bool()?)))?,
        "unlock" => Asked::Unlock,
        "read" => Asked::Read,
        "write" => decoded(|d| Ok(Asked::Write(d.bytes()?)))?,
        "dispose" => Asked::Dispose,
        _ => return Err(wire::unknown_method(at).into()),
    })
}

fn ask_launcher(
    provider: &mut dyn Any,
    method: usize,
    args: &[u8],
    _: &mut Borrowed<'_>,
    handles: &mut Handles,
) -> Dispatched {
    let Launcher(traits, role, desk) = wire::provider(provider)?;
    if let Some(name @ ("send" | "next")) = traits.launcher.get(method).map(String::as_str) {
        let mut decoder = Decoder::new(args);
        let call = if name == "send" {
            let (member, job) = (decoder.unsigned()?, decoder.bytes()?);
            role.send(member, job)
        } else {
            NativeCall::Ready(Ok(role.next(decoder.bytes()?)))
        };
        decoder.finish()?;
        return wire::answer(call, encode_frame, handles);
    }
    let asked = asked(&traits.launcher, method, args)?;
    let answered = match launcher(asked, desk) {
        Answer::Now(answered) => answered,
        Answer::Later(wait) => return answer(NativeCall::Pending(later(wait)), handles),
        Answer::When(ask) => return answer(NativeCall::Pending(when(ask)), handles),
    };
    let mut out = Encoder::new(handles);
    let handle = |out: &mut Encoder<'_>, held| {
        let traits = Arc::clone(traits);
        let number = traits.handle;
        out.handle(Box::new(File { held, traits }), number, ask_file)
    };
    match answered {
        // `version` and the others whose type is no `Result`.
        Ok(Value::Count(count)) => out.unsigned(u64::try_from(count).unwrap_or(1)),
        Ok(Value::Text(text)) => out.string(&text),
        Ok(Value::Known(text)) => {
            out.tag(usize::from(text.is_some()));
            if let Some(text) = text {
                out.string(&text);
            }
        }
        Ok(Value::File(held)) => {
            out.tag(0);
            handle(&mut out, held)?;
        }
        Ok(Value::Maybe(held)) => {
            out.tag(0);
            out.tag(usize::from(held.is_some()));
            if let Some(held) = held {
                handle(&mut out, held)?;
            }
        }
        answered => encode(&answered, &mut out)?,
    }
    Ok(native::Answer::Ready(out.into_bytes()))
}

fn ask_file(
    provider: &mut dyn Any,
    method: usize,
    args: &[u8],
    _: &mut Borrowed<'_>,
    handles: &mut Handles,
) -> Dispatched {
    let File { held, traits } = wire::provider(provider)?;
    let asked = asked(&traits.lock_file, method, args)?;
    let disposes = asked == Asked::Dispose;
    let call = match held.answer(asked) {
        // `dispose!`, whose type is no `Result`.
        Answer::Now(_) if disposes => return Ok(native::Answer::Ready(Vec::new())),
        Answer::Now(answered) => NativeCall::Ready(Ok(answered)),
        // An abandoned wait ends with the lock's holder, and its file with
        // it.
        Answer::Later(wait) => NativeCall::Pending(later(wait)),
        Answer::When(ask) => NativeCall::Pending(when(ask)),
    };
    answer(call, handles)
}

/// The call that ends with `wait`.
fn later(wait: Box<dyn FnOnce() -> Answered + Send>) -> PendingCall<Answered> {
    let (call, completion) = pending(|| ());
    Answer::later(wait, move |answered| completion.complete(Ok(answered)));
    call
}

/// The call that ends when `ask` has its answer.
fn when(ask: Box<dyn FnOnce(Reply)>) -> PendingCall<Answered> {
    let (call, completion) = pending(|| ());
    ask(Box::new(move |answered| completion.complete(Ok(answered))));
    call
}

/// Answers a method whose type is a `Result` that holds no file.
fn answer(call: NativeCall<Answered>, handles: &mut Handles) -> Dispatched {
    let encoded = |answered: Answered, handles: &mut Handles| {
        let mut out = Encoder::new(handles);
        encode(&answered, &mut out)?;
        Ok(out.into_bytes())
    };
    wire::answer(call, encoded, handles)
}

/// Writes a `Result` that holds no file.
fn encode(answered: &Answered, out: &mut Encoder<'_>) -> HostResult<()> {
    let value = match answered {
        Ok(value) => value,
        Err(error) => {
            out.tag(1);
            out.string(error);
            return Ok(());
        }
    };
    out.tag(0);
    match value {
        Value::Nothing(()) => (),
        Value::Bool(value) => out.bool(*value),
        Value::Bytes(bytes) => out.bytes(bytes),
        Value::Count(_) | Value::Text(_) | Value::Known(_) | Value::File(_) | Value::Maybe(_) => {
            return Err(HostError(
                "the launcher gave an answer of another type".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hd_testkit::builds::{Wanted, build};

    use super::*;

    /// Makes the image of the program `main`, for [`ran`].
    fn make(dir: &std::path::Path, main: &str) -> Result<(), String> {
        let host = include_str!("../../../../selfhost/src/host.hd");
        let of = Wanted {
            files: &[("src/main.hd", main), ("src/host.hd", host)],
            // Its image is made of a module for V8, as that of `hd` itself is.
            build: "release",
            hosts: &["host.Compiler", "host.Launcher", "host.Page"],
            ..Wanted::default()
        };
        let wasm = build(&[], &of).module();
        let bytes = crate::engine::program_image(&wasm, hd_base::hash128(&wasm))?;
        std::fs::write(dir.join("program.native"), bytes).map_err(|e| e.to_string())
    }

    /// Runs the program that [`make`] left in `dir` as `hd` runs its own, with `args`.
    fn ran(
        dir: &std::path::Path,
        args: Vec<String>,
        out: Box<dyn std::io::Write + Send>,
    ) -> Result<RunEnd, String> {
        let io = HostIo {
            out,
            err: Box::new(std::io::stderr()),
            input: None,
            process: false,
        };
        let native = hd_run::artifact::Native::open(&dir.join("program.native"))?;
        let contract = hd_host_abi::schema::from_wasm(&native.metadata)?.ok_or("no contract")?;
        let setup = super::super::setup(&contract, args);
        command(native, &contract, &setup, io, &Arc::default())
    }

    /// The lock files that the engine gives a program: what
    /// `tests/command/tests/launcher.hd` has a program on Node do.
    #[test]
    fn a_program_locks_files() -> Result<(), String> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-launcher-native");
        let said = dir.join("out.txt");
        let out = std::fs::File::create(&said).map_err(|e| e.to_string())?;
        let path = dir.join("own.lock").to_string_lossy().into_owned();
        let main = include_str!("../../tests/command/programs/launcher/locks.hd");
        make(&dir, main)?;
        let end = ran(&dir, vec![path], Box::new(out))?;
        assert_eq!(end, RunEnd::Exit(0));
        let expected = include_str!("../../tests/command/programs/launcher/locks.txt");
        assert_eq!(
            std::fs::read_to_string(&said).map_err(|e| e.to_string())?,
            expected.replace("9.8.7", crate::TOOLCHAIN)
        );
        Ok(())
    }

    /// A fault of `hd` in one of its threads ends the command, though another waits for
    /// what that thread was to do (#3384). The process ends with it, so that is this test
    /// again in a process of its own.
    #[test]
    fn a_thread_that_stops_ends_the_command() -> Result<(), String> {
        const INNER: &str = "HD_TEST_STOPPED_THREAD";
        if let Some(dir) = std::env::var_os(INNER) {
            let end = ran(dir.as_ref(), Vec::new(), Box::new(std::io::sink()))?;
            return Err(format!("the program ended: {end:?}"));
        }
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-launcher-stops");
        make(
            &dir,
            include_str!("../../tests/command/programs/launcher/stops.hd"),
        )?;
        let why = |e: std::io::Error| e.to_string();
        let said = dir.join("err.txt");
        // cost: one process, for a fixed program of this test.
        let mut child = std::process::Command::new(std::env::current_exe().map_err(why)?)
            .args(["a_thread_that_stops_ends_the_command", "--nocapture"])
            .env(INNER, &*dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::fs::File::create(&said).map_err(why)?)
            // cost: the same process.
            .spawn()
            .map_err(why)?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(why)? {
                break status;
            }
            if std::time::Instant::now() > until {
                child.kill().map_err(why)?;
                child.wait().map_err(why)?;
                return Err("the command waits for its stopped thread".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let said = std::fs::read_to_string(&said).map_err(why)?;
        assert_eq!(status.code(), Some(i32::from(crate::HD_FAILURE)), "{said}");
        assert!(said.contains("the thread has a fault"), "{said}");
        Ok(())
    }
}

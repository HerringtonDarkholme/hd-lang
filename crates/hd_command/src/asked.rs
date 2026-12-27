//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;
use hd_driver::ide::Query;

use crate::check_cmd::{self, Options, Target};
use crate::engine::EngineKind;
use crate::linter::{Level, Linter};
use crate::repl::Desk;
use crate::{disk, doc_job, lsp_job, stdlib, test_cmd};

pub(crate) mod build;
mod durable;
mod granted;
pub(crate) mod run;

/// The answer to `job`, or why it has none. `desk` has the program's session
/// of a REPL.
pub(crate) fn answer(job: &[u8], desk: &Arc<Desk>) -> Result<Vec<u8>, String> {
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            crate::cache_cap()?;
            // A unit test's driver has the embedded stages already.
            if cfg!(test) {
                return Ok(());
            }
            crate::selfhost::install()
        })
        .clone()?;
    let mut r = Reader::new(job);
    let answer = match r.str() {
        "check" => talk(check, r.rest()),
        "levels" => named(&mut r),
        "tests" => test_cmd::hold(&mut r),
        "test build" => test_cmd::build(&mut r),
        "test programs" => talk(test_cmd::programs, r.rest()),
        "test keep" => test_cmd::keep(&mut r),
        "test run" => test_cmd::run(&mut r),
        "tested" => test_cmd::tested(&mut r),
        "test source" => test_cmd::source(&mut r),
        "std" => whole(&r).and_then(|()| doc_job::std()),
        "doc" => talk(
            |mut r| {
                let program = taken(&mut r)?;
                whole(&r)?;
                doc_job::checked(program)
            },
            r.rest(),
        ),
        "examples" => {
            let texts: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
            whole(&r).and_then(|()| doc_job::examples(&texts))
        }
        "page-files" => whole(&r).map(|()| doc_job::page_files()),
        "analyze" => {
            let program = program(&mut r)?;
            let (root, kind) = (r.str(), r.u8());
            let (file, offset) = (r.str().to_owned(), r.u32());
            let open: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
            whole(&r)?;
            let ask = lsp_job::ask_of(kind)?;
            let mut out = Writer::default();
            out.blob(&lsp_job::run(
                program,
                root,
                Query { file, offset, ask },
                &open,
            ));
            Ok(out.bytes)
        }
        "source" => {
            let (root, module, completed) = (r.str(), r.str(), r.u8() == 1);
            whole(&r).map(|()| lsp_job::source(root, module, completed))
        }
        "close" => {
            let root = r.str();
            whole(&r).map(|()| {
                lsp_job::close(root);
                Vec::new()
            })
        }
        "session" => {
            let (engine, terminal) = (r.u8(), r.u8() == 1);
            let engine = if engine == 1 {
                EngineKind::Wasmtime
            } else {
                EngineKind::Node
            };
            let program = taken(&mut r)?;
            whole(&r).and_then(|()| desk.open(engine, terminal, program))
        }
        "repl" => in_session(r.rest(), desk),
        "reply" => reply(r.blob().to_vec()),
        "kept" => build::tables(&mut r),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "granted" => granted::granted(&mut r),
        "module" => talk(build::module, r.rest()),
        "package" => talk(build::package, r.rest()),
        "write" => build::write(&mut r),
        "native" => build::native(&mut r),
        "prebuilt" => build::prebuilt(&mut r),
        "real" => build::real(&mut r),
        "digest" => build::digest(&mut r),
        "exec" => run::exec(&mut r),
        "runs" => durable::list(&mut r),
        "cancel" => durable::cancel(&mut r),
        "pinned" => durable::pinned(&mut r),
        "resume" => durable::resume(&mut r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    };
    // A std that cannot be read fails the command, whatever it found.
    let unread = stdlib::errors();
    if unread.is_empty() {
        answer
    } else {
        Err(unread.join("\n"))
    }
}

/// The program and this side are of one build, so a job that does not read
/// whole is a bug of `hd`.
pub(crate) fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        return Ok(());
    }
    Err("a malformed job for the compiler".to_owned())
}

/// Checks the kept programs that the job names, with the texts it holds in
/// place of what is on disk.
fn check(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let targets: Vec<_> = (0..r.count())
        .map(|_| (build::number(r), text(r), text(r)))
        .collect();
    let (tests, all) = (r.u8() == 1, r.u8() == 1);
    let levels = levels(r)?;
    let written: Vec<(&str, &str)> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    // The check before may have entries that this one reads.
    crate::join_publishing();
    let targets = targets.into_iter().map(|(at, only, member)| {
        let mut program = disk::Program::clone(&*build::kept().program(at)?);
        for (listed, text) in &written {
            program.sources.set_text(listed, text);
        }
        Ok(Target {
            program,
            only: only.map(str::to_owned),
            member: member.map(str::to_owned),
        })
    });
    let targets = targets.collect::<Result<_, String>>()?;
    let lint = linter(levels);
    let (diags, checked) = check_cmd::checked(targets, &Options { tests, all, lint });
    let mut out = Writer::default();
    out.u64(checked as u64);
    out.bytes.extend(encode(&diags));
    Ok(out.bytes)
}

/// The engine that a job names.
pub(crate) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    build::engine(r)
}

/// The module that a job names, which nothing names after it.
pub(crate) fn module(r: &mut Reader<'_>) -> Result<build::Module, String> {
    let at = build::number(r);
    build::kept().take(at)
}

/// The number of a program that later jobs name too.
pub(crate) fn number(r: &mut Reader<'_>) -> usize {
    build::number(r)
}

/// The program of a number.
pub(crate) fn loaded(at: usize) -> Result<disk::Program, String> {
    let program = build::kept().program(at)?;
    Ok(Arc::unwrap_or_clone(program))
}

/// The number of a program that no job loaded.
#[cfg(test)]
pub(crate) fn keep(program: disk::Program) -> usize {
    usize::try_from(build::kept().keep(program)).expect("a number of a program")
}

/// Forgets a program, whose number then names nothing.
pub(crate) fn forget(at: usize) {
    drop(build::kept().take_program(at));
}

/// The program that a job names, which nothing names after it.
pub(crate) fn program(r: &mut Reader<'_>) -> Result<disk::Program, String> {
    let at = build::number(r);
    build::kept().take_program(at)
}

/// The same, or none.
pub(crate) fn taken(r: &mut Reader<'_>) -> Result<Option<disk::Program>, String> {
    (r.u8() == 1).then(|| program(r)).transpose()
}

/// A job of a REPL's session. What the program that runs writes and reads
/// there is this process's.
#[cfg(feature = "wasmtime")]
fn in_session(job: &[u8], desk: &Arc<Desk>) -> Result<Vec<u8>, String> {
    let mut out = vec![0];
    out.extend(desk.answer(job.to_vec())?);
    Ok(out)
}

/// The same, where it asks for that.
#[cfg(not(feature = "wasmtime"))]
fn in_session(job: &[u8], desk: &Arc<Desk>) -> Result<Vec<u8>, String> {
    let desk = Arc::clone(desk);
    talk(move |mut r| desk.answer(r.rest().to_vec()), job)
}

/// A job that asks the program something while it runs ([`ask`]), as `hd
/// lint` has it render the documentation whose links it checks. What such a
/// job answers starts with a byte: 0 for its end, or the kind of a
/// [`Question`], whose answer the program gives with the job `reply`.
struct Talk {
    said: mpsc::Receiver<Said>,
    replies: mpsc::Sender<Vec<u8>>,
}

/// What a job asks (`selfhost/src/command/compile.hd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Question {
    /// Which links of the documentation it holds lead to nothing.
    Links,
    /// Of a REPL's session: to write or read a standard stream.
    #[cfg(not(feature = "wasmtime"))]
    Stream,
}

impl Question {
    fn kind(self) -> u8 {
        match self {
            Question::Links => 1,
            #[cfg(not(feature = "wasmtime"))]
            Question::Stream => 1,
        }
    }
}

/// A question, or without its kind the end of the job.
type Said = (Option<Question>, Result<Vec<u8>, String>);

/// The job that waits for a reply.
static TALK: Mutex<Option<Talk>> = Mutex::new(None);

/// The other end, for the job's threads, of which one asks at a time.
type Asking = (mpsc::Sender<Said>, mpsc::Receiver<Vec<u8>>);
static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

/// Ends the talk with its job, so that nothing waits for one that panicked.
struct Ends;

impl Drop for Ends {
    fn drop(&mut self) {
        *lock(&ASKING) = None;
    }
}

/// Runs `job` on the fields of a job, `holds`, until it ends or asks.
fn talk(
    job: impl FnOnce(Reader<'_>) -> Result<Vec<u8>, String> + Send + 'static,
    holds: &[u8],
) -> Result<Vec<u8>, String> {
    let holds = holds.to_vec();
    let (says, said) = mpsc::channel();
    let (replies, answers) = mpsc::channel();
    *lock(&ASKING) = Some((says.clone(), answers));
    // cost: one thread for each such job.
    std::thread::Builder::new()
        .stack_size(hd_sched::pool::WORKER_STACK)
        .spawn(move || {
            let ends = Ends;
            let answer = job(Reader::new(&holds));
            // Before the program hears of the end, and starts the next talk.
            drop(ends);
            // The program that reads it may have ended.
            let _ = says.send((None, answer));
        })
        .map_err(|e| e.to_string())?;
    listen(Talk { said, replies })
}

/// What the job of `talk` says next.
fn listen(talk: Talk) -> Result<Vec<u8>, String> {
    let said = hd_base::work::waiting(|| talk.said.recv());
    let (asks, said) = said.map_err(|_| "the compiler failed".to_owned())?;
    if asks.is_some() {
        *lock(&TALK) = Some(talk);
    }
    let mut out = vec![asks.map_or(0, Question::kind)];
    out.extend(said?);
    Ok(out)
}

/// Gives the job that asked `answer`, and runs it on.
fn reply(answer: Vec<u8>) -> Result<Vec<u8>, String> {
    let talk = lock(&TALK).take().ok_or("no job of the compiler asked")?;
    (talk.replies.send(answer)).map_err(|_| "the compiler failed".to_owned())?;
    listen(talk)
}

/// Asks the program what `kind` says of `holds`, from a job of [`talk`].
pub(crate) fn ask(kind: Question, holds: Vec<u8>) -> Result<Vec<u8>, String> {
    let gone = || "the program hd ended".to_owned();
    let asking = lock(&ASKING);
    let (says, replied) = asking.as_ref().ok_or_else(gone)?;
    says.send((Some(kind), Ok(holds))).map_err(|_| gone())?;
    hd_base::work::waiting(|| replied.recv()).map_err(|_| gone())
}

/// Runs `job` for a test, whose program gives `answer` to each question about
/// links, and says of each `hd.toml` that nothing goes there.
#[cfg(all(test, unix))]
pub(crate) fn told<T>(answer: &[u8], job: impl FnOnce() -> T) -> T {
    // One job asks at a time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let (says, said) = mpsc::channel();
    let (replies, answers) = mpsc::channel();
    *lock(&ASKING) = Some((says, answers));
    std::thread::scope(|s| {
        // cost: one thread for the test's program.
        s.spawn(|| {
            for (question, _) in said {
                let links = question == Some(Question::Links);
                let _ = replies.send(if links { answer.to_vec() } else { vec![0] });
            }
        });
        let ends = Ends;
        let done = job();
        drop(ends);
        done
    })
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The `--target` and `--jobs` of a command line.
pub(crate) struct Settings<'a> {
    target: Option<&'a str>,
    jobs: u64,
}

pub(crate) fn settings<'a>(r: &mut Reader<'a>) -> Settings<'a> {
    Settings {
        target: text(r),
        jobs: r.u64(),
    }
}

impl Settings<'_> {
    pub(crate) fn set(&self) -> Result<(), String> {
        if let Some(target) = self.target {
            crate::set_target(crate::parse_target(target)?);
        }
        if self.jobs > 0 {
            crate::set_jobs(usize::try_from(self.jobs).unwrap_or(usize::MAX));
        }
        Ok(())
    }
}

fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    (r.u8() == 1).then(|| r.str())
}

pub(crate) fn put_text(out: &mut Writer, text: Option<&str>) {
    out.u8(text.is_some().into());
    if let Some(text) = text {
        out.str(text);
    }
}

/// The levels of `hd lint`; none for `hd check`.
fn levels(r: &mut Reader<'_>) -> Result<Option<Vec<(String, Level)>>, String> {
    if r.u8() == 0 {
        return Ok(None);
    }
    (0..r.count())
        .map(|_| {
            let name = r.str().to_owned();
            let level = match r.u8() {
                1 => Level::Allow,
                2 => Level::Warn,
                3 => Level::Deny,
                _ => return Err("a malformed lint level".to_owned()),
            };
            Ok((name, level))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// Whether the levels of the command name lints. A package's own levels are
/// read with it.
fn named(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let levels = levels(r)?;
    whole(r)?;
    if let Some(linter) = linter(levels) {
        linter.policy(None).map_err(|error| error.message)?;
    }
    Ok(Vec::new())
}

/// The command's linter, which its jobs share.
fn linter(levels: Option<Vec<(String, Level)>>) -> Option<Arc<Linter>> {
    static LINTER: Mutex<Option<Arc<Linter>>> = Mutex::new(None);
    let levels = levels?;
    let mut kept = lock(&LINTER);
    if let Some(linter) = kept.as_ref().filter(|l| l.levels() == levels) {
        return Some(Arc::clone(linter));
    }
    let linter = Arc::new(Linter::new(levels));
    Some(Arc::clone(kept.insert(linter)))
}

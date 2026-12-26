//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};

use hd_base::SliceSort as _;
use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::{Diag, encode};
use hd_driver::ide::Query;
use hd_project::SourceSet as _;

use crate::check_cmd::{self, Options};
use crate::engine::EngineKind;
use crate::linter::{Level, Linter};
use crate::repl::Desk;
use crate::{disk, doc_job, lsp_job, stdlib};

pub(crate) mod build;
mod durable;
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
        "check" => check(&mut r),
        "files" => files(&mut r),
        "fixed" => fixed(&mut r),
        "std" => whole(&r).and_then(|()| doc_job::std()),
        "doc" => {
            let directory = text(&mut r);
            whole(&r).and_then(|()| doc_job::checked(directory.map(Path::new)))
        }
        "examples" => {
            let texts: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
            whole(&r).and_then(|()| doc_job::examples(&texts))
        }
        "page-files" => whole(&r).map(|()| doc_job::page_files()),
        "analyze" => {
            let (root, kind) = (r.str(), r.u8());
            let (file, offset) = (r.str().to_owned(), r.u32());
            let open: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
            whole(&r)?;
            let ask = lsp_job::ask_of(kind)?;
            lsp_job::run(root, Query { file, offset, ask }, &open).map(|answer| {
                let mut out = Writer::default();
                out.blob(&answer);
                out.bytes
            })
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
            whole(&r).and_then(|()| desk.open(engine, terminal))
        }
        "repl" => in_session(r.rest().to_vec(), desk),
        "reply" => reply(r.blob().to_vec()),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "module" => build::module(&mut r),
        "package" => build::package(&mut r),
        "write" => build::write(&mut r),
        "native" => build::native(&mut r),
        "prebuilt" => build::prebuilt(&mut r),
        "libraries" => build::libraries(&mut r),
        "digest" => build::digest(&mut r),
        "exec" => run::exec(&mut r),
        "runs" => durable::list(&mut r),
        "cancel" => durable::cancel(&mut r),
        "providers" => durable::providers(&mut r),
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
fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        return Ok(());
    }
    Err("a malformed job for the compiler".to_owned())
}

fn check(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = text(r).map(Into::into);
    let packages = (0..r.count()).map(|_| r.str().to_owned()).collect();
    let (tests, all) = (r.u8() == 1, r.u8() == 1);
    let target = text(r);
    let jobs = r.u64();
    let levels = levels(r)?;
    whole(r)?;
    if let Some(target) = target {
        crate::set_target(crate::parse_target(target)?);
    }
    if jobs > 0 {
        crate::set_jobs(usize::try_from(jobs).unwrap_or(usize::MAX));
    }
    let options = Options {
        file,
        packages,
        tests,
        all,
        lint: linter(levels)?,
    };
    talk(move || {
        let (diags, checked) = check_cmd::checked(&options);
        let mut out = Writer::default();
        out.u64(checked as u64);
        out.bytes.extend(encode(&diags));
        Ok(out.bytes)
    })
}

/// A job of a REPL's session. What the program that runs writes and reads
/// there is this process's.
#[cfg(feature = "wasmtime")]
fn in_session(job: Vec<u8>, desk: &Arc<Desk>) -> Result<Vec<u8>, String> {
    let mut out = vec![0];
    out.extend(desk.answer(job)?);
    Ok(out)
}

/// The same, where it asks for that.
#[cfg(not(feature = "wasmtime"))]
fn in_session(job: Vec<u8>, desk: &Arc<Desk>) -> Result<Vec<u8>, String> {
    let desk = Arc::clone(desk);
    talk(move || desk.answer(job))
}

/// A job that asks the program something while it runs ([`ask`]), as `hd
/// lint` has it render the documentation whose links it checks. What such a
/// job answers starts with a byte: 0 for its end, 1 for a question, whose
/// answer the program gives with the job `reply`.
struct Talk {
    said: mpsc::Receiver<(bool, Result<Vec<u8>, String>)>,
    replies: mpsc::Sender<Vec<u8>>,
}

/// The job that waits for a reply.
static TALK: Mutex<Option<Talk>> = Mutex::new(None);

/// The other end, for the job's threads, of which one asks at a time.
type Asking = (
    mpsc::Sender<(bool, Result<Vec<u8>, String>)>,
    mpsc::Receiver<Vec<u8>>,
);
static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

/// Ends the talk with its job, so that nothing waits for one that panicked.
struct Ends;

impl Drop for Ends {
    fn drop(&mut self) {
        *lock(&ASKING) = None;
    }
}

/// Runs `job` until it ends or asks.
fn talk(job: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) -> Result<Vec<u8>, String> {
    let (says, said) = mpsc::channel();
    let (replies, answers) = mpsc::channel();
    *lock(&ASKING) = Some((says.clone(), answers));
    // cost: one thread for each such job.
    std::thread::Builder::new()
        .stack_size(hd_sched::pool::WORKER_STACK)
        .spawn(move || {
            let ends = Ends;
            let answer = job();
            // Before the program hears of the end, and starts the next talk.
            drop(ends);
            // The program that reads it may have ended.
            let _ = says.send((false, answer));
        })
        .map_err(|e| e.to_string())?;
    listen(Talk { said, replies })
}

/// What the job of `talk` says next.
fn listen(talk: Talk) -> Result<Vec<u8>, String> {
    let (asks, said) = (talk.said.recv()).map_err(|_| "the compiler failed".to_owned())?;
    if asks {
        *lock(&TALK) = Some(talk);
    }
    let mut out = vec![u8::from(asks)];
    out.extend(said?);
    Ok(out)
}

/// Gives the job that asked `answer`, and runs it on.
fn reply(answer: Vec<u8>) -> Result<Vec<u8>, String> {
    let talk = lock(&TALK).take().ok_or("no job of the compiler asked")?;
    (talk.replies.send(answer)).map_err(|_| "the compiler failed".to_owned())?;
    listen(talk)
}

/// Asks the program `question`, from a job of [`talk`].
pub(crate) fn ask(question: Vec<u8>) -> Result<Vec<u8>, String> {
    let gone = || "the program hd ended".to_owned();
    let asking = lock(&ASKING);
    let (says, replied) = asking.as_ref().ok_or_else(gone)?;
    says.send((true, Ok(question))).map_err(|_| gone())?;
    replied.recv().map_err(|_| gone())
}

/// Runs `job` for a test, whose program gives `answer` to each question.
#[cfg(test)]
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
            for _ in said {
                let _ = replies.send(answer.to_vec());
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

fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    (r.u8() == 1).then(|| r.str())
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

/// The command's linter, which its jobs share.
fn linter(levels: Option<Vec<(String, Level)>>) -> Result<Option<Arc<Linter>>, String> {
    static LINTER: Mutex<Option<Arc<Linter>>> = Mutex::new(None);
    let Some(levels) = levels else {
        return Ok(None);
    };
    let mut kept = lock(&LINTER);
    if let Some(linter) = kept.as_ref().filter(|l| l.levels() == levels) {
        return Ok(Some(Arc::clone(linter)));
    }
    let named = !levels.is_empty();
    let linter = Arc::new(Linter::new(levels));
    // A wrong name is an error before any package is read. A package's own
    // levels are read with it.
    if named && let Err(error) = linter.policy(None) {
        return Err(error.message);
    }
    Ok(Some(Arc::clone(kept.insert(linter))))
}

/// The files that `hd COMMAND --fix` may change, in the order of the names
/// that reports give them. A capability fix inserts a grant into `hd.toml`,
/// which is no source, so it is never parsed as hd.
fn files(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let command = r.str();
    whole(r)?;
    let found = disk::targets(&[])?;
    if found.workspace.is_some() {
        return Err(format!(
            "`hd {command} --fix` works on one package, and this is a workspace root; run it in a member's directory"
        ));
    }
    let root = found.package.ok_or_else(|| crate::no_package(command))?;
    let sources = disk::load_package(&root)?.sources;
    let mut files: Vec<(String, String, std::path::PathBuf)> = sources
        .list()
        .into_iter()
        .map(|e| {
            (
                sources.display(&e.path),
                e.path.clone(),
                sources.disk_path(&e.path),
            )
        })
        .collect();
    let manifest = "hd.toml".to_owned();
    files.push((manifest.clone(), manifest, root.join("hd.toml")));
    files.sort_stable();
    let mut out = Writer::default();
    out.len_of(&files);
    for (shown, listed, path) in &files {
        out.str(shown);
        out.str(listed);
        out.str(&path.to_string_lossy());
    }
    Ok(out.bytes)
}

fn fixed(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let levels = levels(r)?;
    let texts: Vec<(&str, &str)> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let lint = linter(levels)?;
    let root = disk::targets(&[])?.package.ok_or("the package is gone")?;
    // What the package grants and requires is of the manifest as fixed.
    let manifest = texts.iter().find(|(listed, _)| *listed == "hd.toml");
    let program = disk::load_package_with(&root, manifest.map(|&(_, text)| text)).map(|mut p| {
        for (listed, text) in &texts {
            p.sources.set_text(listed, text);
        }
        p
    });
    talk(move || {
        Ok(encode(&match program {
            Ok(program) => check_cmd::fix_package(program, lint),
            Err(e) => vec![Diag::error(None, &e)],
        }))
    })
}

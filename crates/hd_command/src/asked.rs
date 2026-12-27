//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::{Arc, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_driver::ide::Query;

use crate::engine::EngineKind;
use crate::repl::Desk;
use crate::{check_cmd, disk, doc_job, lsp_job, stdlib, test_cmd, test_run};

pub(crate) mod build;
pub(crate) mod cache;
mod durable;
mod granted;
pub(crate) mod run;
#[cfg(not(feature = "wasmtime"))]
pub(crate) mod talk;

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
        "check" => check_cmd::targets(&mut r),
        "check roles" => deep(check_cmd::roles, r.rest()),
        "tests" => test_cmd::hold(&mut r),
        "test kept" => test_cmd::kept(&mut r),
        "test build" => test_cmd::build(&mut r),
        "test programs" => deep(test_cmd::programs, r.rest()),
        "test keep" => test_cmd::keep(&mut r),
        "test classes" => test_cmd::classes(&mut r),
        "test frames" => deep(test_cmd::frames, r.rest()),
        "test run" => test_run::on_wasmtime(&mut r),
        "test node" => test_run::on_node(&mut r),
        "tested" => test_run::tested(&mut r),
        "test source" => test_cmd::source(&mut r),
        "std" => whole(&r).and_then(|()| doc_job::std()),
        "doc" => deep(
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
        #[cfg(not(feature = "wasmtime"))]
        "reply" => talk::reply(r.blob().to_vec()),
        "compiler" => whole(&r).and_then(|()| cache::compiler()),
        "found" => cache::found(&mut r),
        "keep" => cache::keep(&mut r),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "granted" => granted::granted(&mut r),
        "module" => deep(build::module, r.rest()),
        "package" => deep(build::package, r.rest()),
        "write" => build::write(&mut r),
        "native" => build::native(&mut r),
        "prebuilt" => build::prebuilt(&mut r),
        "paths" => build::paths(&mut r),
        "node" => crate::node::site(&mut r),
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

/// The module that a job names, which nothing names after it.
#[cfg(feature = "wasmtime")]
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
    talk::talk(move |mut r| desk.answer(r.rest().to_vec()), job)
}

/// Runs `job` on the fields of a job, `holds`, on a stack that a build needs.
fn deep(
    job: impl FnOnce(Reader<'_>) -> Result<Vec<u8>, String> + Send,
    holds: &[u8],
) -> Result<Vec<u8>, String> {
    std::thread::scope(|scope| {
        // cost: one thread for each such job.
        let ran = std::thread::Builder::new()
            .stack_size(hd_sched::pool::WORKER_STACK)
            .spawn_scoped(scope, || job(Reader::new(holds)))
            .map_err(|e| e.to_string())?;
        let answer = hd_base::work::uncounted(|| ran.join());
        answer.map_err(|_| "the compiler failed".to_owned())?
    })
}

#[cfg(not(feature = "wasmtime"))]
fn lock<T>(shared: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

//! What `hd lsp` asks of the compiler (`selfhost/src/command/lsp.hd`): one run
//! of the front stage for each request that needs one, over the project on the
//! disk with the editor's texts, and the files that a run read.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use hd_base::HashMap;
use hd_base::wire::Writer;
use hd_cache::{DeferredStore, Recent};
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Host, Packages, Reuse};

use crate::{Wall, disk, executor, stdlib};

/// What the runs of a session leave for the next ones.
#[derive(Default)]
struct Session {
    /// The cache entries the last two requests read or wrote, so a request
    /// reads from memory what the one before read from disk.
    recent: Recent,
    /// The project loaded last.
    program: Option<disk::Program>,
    /// What the runs of each project with an open document decoded.
    reuse: HashMap<String, Reuse>,
    /// The last completion's run, and the last other one, each with its
    /// project.
    completed: Option<(String, Answered)>,
    refers: Option<(String, Answered)>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn session<T>(run: impl FnOnce(&mut Session) -> T) -> T {
    let mut kept = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    run(kept.get_or_insert_with(Session::default))
}

/// The kind of a question about a name, as `compile.hd` numbers it.
pub(crate) fn ask_of(kind: u8) -> Result<Ask, String> {
    match kind {
        0 => Ok(Ask::Refers),
        1 => Ok(Ask::Uses),
        2 => Ok(Ask::Complete),
        _ => Err(format!("no question {kind}")),
    }
}

/// The front stage's answer to `query` about the project `root`, `package:`
/// and a directory or `file:` and a file, as it is now with the texts of its
/// open documents.
///
/// # Errors
/// The project does not load.
pub(crate) fn run(root: &str, query: Query, open: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let program = if let Some(dir) = root.strip_prefix("package:") {
        disk::load_package(Path::new(dir))
    } else if let Some(file) = root.strip_prefix("file:") {
        disk::load_file(Path::new(file))
    } else {
        Err(format!("no project `{root}`"))
    }?;
    if let Some(d) = program.problems.iter().find(|d| d.is_error()) {
        return Err(match &d.file {
            Some(file) => format!("{file}: {}", d.message),
            None => d.message.clone(),
        });
    }
    session(|session| {
        // Answer first, then publish (`crates/hd_cache/DESIGN.md` §5.4): the
        // entries reach the disk on a thread of their own.
        let store = DeferredStore::new(crate::disk_store());
        let ran = {
            let recent = session.recent.over(&store);
            let clock = Wall(Instant::now());
            let host = Host {
                std: program.std,
                render_tir: &[],
                sources: &program.sources,
                store: &recent,
                clock: &clock,
                executor: executor(),
            };
            let packages = Packages {
                reuse: Some(session.reuse.entry(root.to_owned()).or_default()),
                ..program.packages()
            };
            let complete = query.ask == Ask::Complete;
            let ran = analyze(&host, &program.package, packages, open, query);
            let kept = if complete {
                &mut session.completed
            } else {
                &mut session.refers
            };
            kept.insert((root.to_owned(), ran)).1.answer.clone()
        };
        session.recent.turn();
        // One run publishes at a time; this run read the last one's entries
        // from `recent`, so it waits for that publication only now, after its
        // work.
        crate::join_publishing();
        crate::publish_behind(store);
        session.program = Some(program);
        Ok(ran)
    })
}

/// The file of the module `module` in the last run of `root` that asked for a
/// completion, or for something else: a byte that says whether there is one,
/// its name, its absolute path if it has one, and its text.
pub(crate) fn source(root: &str, module: &str, completed: bool) -> Vec<u8> {
    let mut out = Writer::default();
    session(|session| {
        let ran = if completed {
            &session.completed
        } else {
            &session.refers
        };
        let ran = ran.as_ref().filter(|(of, _)| of == root);
        let Some((file, text)) = ran.and_then(|(_, ran)| ran.file(module)) else {
            return out.u8(0);
        };
        out.u8(1);
        out.str(file);
        let path = path_of(session.program.as_ref(), file);
        out.u8(u8::from(path.is_some()));
        if let Some(path) = path {
            out.str(&path);
        }
        out.str(text);
    });
    out.bytes
}

/// The absolute path of `file` as the project loaded last lists it.
fn path_of(program: Option<&disk::Program>, file: &str) -> Option<String> {
    // A std file, as the driver names it, is under std's root.
    let full = if let Some(rest) = file.strip_prefix("<std>/") {
        stdlib::root()?.join(rest)
    } else if file.starts_with('<') {
        return None;
    } else {
        program?.sources.disk_path(file)
    };
    full.is_absolute()
        .then(|| full.to_string_lossy().into_owned())
}

/// Forgets the project `root`, which has no open document.
pub(crate) fn close(root: &str) {
    session(|session| {
        session.reuse.remove(root);
        session.completed.take_if(|(of, _)| of == root);
        session.refers.take_if(|(of, _)| of == root);
    });
}

#[cfg(all(test, feature = "wasmtime"))]
#[path = "lsp_job_tests.rs"]
mod tests;

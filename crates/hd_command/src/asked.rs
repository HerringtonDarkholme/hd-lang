//! What the program `hd` asks of the host (`selfhost/src/unified/inside.hd` and
//! `selfhost/src/command/compile.hd` say what each job holds): what runs on an
//! engine, and what std has no name for. It compiles by itself.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::Arc;

use hd_base::wire::{Reader, Writer};

use crate::repl::Desk;
use crate::{stdlib, test_cmd, test_run};

pub(crate) mod build;
mod durable;
pub(crate) mod run;
pub(crate) mod talk;

/// The files beside the doc pages, by path below the output directory. The
/// same bundle and fonts work over file: and HTTP.
const DOC_ASSETS: &[(&str, &[u8])] = &[
    (
        "style.css",
        concat!(
            include_str!("../doc-ui/static/theme.css"),
            include_str!("../doc-ui/style.css")
        )
        .as_bytes(),
    ),
    ("assets/doc.js", include_bytes!("../doc-ui/assets/doc.js")),
    (
        "assets/favicon.svg",
        include_bytes!("../doc-ui/static/favicon.svg"),
    ),
    (
        "fonts/dm-mono-OFL.txt",
        include_bytes!("../doc-ui/static/fonts/dm-mono-OFL.txt"),
    ),
    (
        "fonts/dm-mono-latin.woff2",
        include_bytes!("../doc-ui/static/fonts/dm-mono-latin.woff2"),
    ),
    (
        "fonts/fonts.css",
        include_bytes!("../doc-ui/static/fonts/fonts.css"),
    ),
    (
        "fonts/inter-OFL.txt",
        include_bytes!("../doc-ui/static/fonts/inter-OFL.txt"),
    ),
    (
        "fonts/inter-latin.woff2",
        include_bytes!("../doc-ui/static/fonts/inter-latin.woff2"),
    ),
];

macro_rules! doc_templates {
    ($($name:literal)*) => {
        [$(($name, include_str!(concat!("../doc-ui/templates/", $name, ".html")))),*]
    };
}

/// The fragments of the HTML doc pages, by name.
const DOC_TEMPLATES: [(&str, &str); 30] = doc_templates!(
    "allcode" "arrow" "block" "declaration" "detail" "directory" "enum" "example" "fn" "folder"
    "github" "group" "heading" "intro" "item" "kinds" "member" "methods" "module" "nav" "outline"
    "page" "reading" "repository" "separator" "split" "struct" "symbol" "trait" "type"
);

/// How a job runs: inline on the launcher's thread when it compiles nothing
/// and reads no large file, or on a worker thread otherwise so other tasks
/// keep running.
pub(crate) enum Dispatch {
    Now(Result<Vec<u8>, String>),
    Later(Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>),
    /// The program `hd` is done, with this status.
    Ended(u8),
}

/// The next event of a trace.
fn traced(r: &mut Reader<'_>) -> hd_base::trace::Event {
    let cat = match r.u8() {
        0 => "phase",
        1 => "task",
        2 => "made",
        _ => "read",
    };
    let (thread, start_us, end) = (r.u32(), r.u64(), r.u64());
    hd_base::trace::Event {
        cat,
        thread,
        start_us,
        dur_us: end.saturating_sub(start_us),
        name: r.str().to_owned(),
    }
}

/// Dispatches `job` inline or onto a worker thread, right where each job is
/// handled. `desk` has the program's session of a REPL.
pub(crate) fn dispatch(job: Vec<u8>, desk: Arc<Desk>) -> Dispatch {
    let mut r = Reader::new(&job);
    let kind = r.str();
    match kind {
        // Pure in-memory or bounded metadata/stat jobs: compile nothing, read
        // no large file, and never block on another process or lock.
        "std" => Dispatch::Now(whole(&r).and_then(|()| {
            let place = stdlib::place()?;
            let mut out = Writer::default();
            out.str(&place.root.to_string_lossy());
            out.str(&place.manifest.to_string_lossy());
            out.str(place.remedy);
            out.hash(hd_program::STD_HASH);
            Ok(out.bytes)
        })),
        // `hd`: the path of this program, which hashes it: it is the runner too.
        "hd" => Dispatch::Now(whole(&r).map(|()| {
            let hd = std::env::current_exe().unwrap_or_default();
            let mut out = Writer::default();
            out.str(&hd.to_string_lossy());
            out.bytes
        })),
        // The module that a profiler is to know, for `hd --symbols`.
        "symbols" => Dispatch::Now(whole(&r).map(|()| crate::launcher::symbols::told())),
        // How the user's program ended, for `hd --epilogue`.
        "ended" => Dispatch::Now(whole(&r).map(|()| run::ended())),
        // What the program `hd` has to say of the cache as it ends.
        "cache failed" => {
            let why = r.str();
            crate::warn_cache_write(&crate::cache_dir(), &why);
            Dispatch::Now(whole(&r).map(|()| Vec::new()))
        }
        "cache collect" => {
            crate::spawn_collection(&crate::cache_dir());
            Dispatch::Now(whole(&r).map(|()| Vec::new()))
        }
        // What the compiler in the program did and when
        // (`selfhost/src/unified/trace.hd`).
        "trace" => {
            let now = r.u64();
            let events: Vec<_> = (0..r.count()).map(|_| traced(&mut r)).collect();
            let work: Vec<u64> = (0..r.count()).map(|_| r.u64()).collect();
            Dispatch::Now(whole(&r).map(|()| {
                hd_base::trace::adopt(now, events);
                for (&counter, n) in hd_base::work::Counter::ALL.iter().zip(work) {
                    hd_base::work::add(counter, n);
                }
                Vec::new()
            }))
        }
        // The last that the program `hd` does. Its memory goes with the process, which
        // takes a tenth of the time that it takes to free each thing of it. Before the
        // user's program runs in this process it frees what it has.
        "done" => {
            let status = r.u8();
            match whole(&r) {
                Ok(()) if !run::waits() => Dispatch::Ended(status),
                done => Dispatch::Now(done.map(|()| Vec::new())),
            }
        }
        "paths" => Dispatch::Now(build::paths(&mut r)),
        "exec" => run::dispatch_exec(&mut r),
        "serving" => {
            let (work, talk) = (r.rest().to_vec(), Arc::clone(&desk.talk));
            Dispatch::Now(talk.serve(move || answer(&work, &desk)))
        }
        "stage" => Dispatch::Now(desk.talk.told(r.rest().to_vec())),
        "tested" => test_run::tested(&mut r),
        // At most the tail of an image is read, and a module is taken as it came: a thread
        // for the answer would cost more than that.
        "module" => Dispatch::Now(build::module(job)),
        "keep code" => {
            let (key, from) = (r.hash(), r.pos());
            crate::engine::in_process::keep_code(key, job, from);
            Dispatch::Now(Ok(Vec::new()))
        }
        "compiler" | "open image" | "target" => Dispatch::Now(answer(&job, &desk)),
        _ => Dispatch::Later(Box::new(move || answer(&job, &desk))),
    }
}

/// The answer to a job that waits for something: it runs a program, writes a file,
/// copies large doc assets, starts Node, or `fsync`s a directory.
fn answer(job: &[u8], desk: &Desk) -> Result<Vec<u8>, String> {
    let r = &mut Reader::new(job);
    match r.str() {
        "durable" => durable::run(r, desk),
        // What a REPL's session asks of the host where the program builds its
        // inputs (`selfhost/src/unified/repl_desk.hd`).
        "guest" => desk.answer(r.rest().to_vec()),
        "bytes" => build::bytes(r),
        // The files that this `hd` holds for the doc pages: the templates and `DOC_ASSETS`.
        "page-files" => whole(r).map(|()| {
            let mut out = Writer::default();
            out.len_of(&DOC_TEMPLATES);
            for (name, text) in DOC_TEMPLATES {
                out.str(name);
                out.str(text);
            }
            out.len_of(DOC_ASSETS);
            for (path, bytes) in DOC_ASSETS {
                out.str(path);
                out.blob(bytes);
            }
            out.bytes
        }),
        // What the program `hd` needs to make the code of modules itself.
        "target" => whole(r).and_then(|()| crate::engine::in_process::target()),
        "code" => {
            let key = r.hash();
            whole(r).map(|()| crate::engine::in_process::code(key))
        }
        // A module that hd's own link did not write, which its code generation trusts.
        "check module" => hd_host::check_module(r.rest())
            .map(|()| Vec::new())
            .map_err(|why| format!("{why:#}")),
        // Where an input of a REPL has its globals beside the others'.
        "place beside" => {
            let (native_mem, places) = (flag(r), number(r));
            whole(r).and_then(|()| {
                let place = hd_host::place_beside(native_mem, places)
                    .ok_or("the session has too many globals and tables")?;
                Ok(place.to_le_bytes().to_vec())
            })
        }
        "node" => crate::node::site(r),
        "sync-dir" => {
            let path = r.str().to_owned();
            whole(r).and_then(|()| {
                sync_dir(&path)
                    .map(|()| Vec::new())
                    .map_err(|e| e.to_string())
            })
        }
        "test run" => test_run::here(r),
        "test node" => test_run::on_node(r),
        "session" => {
            let (engine, terminal) = (build::engine(r)?, flag(r));
            whole(r).and_then(|()| desk.open(engine, terminal))
        }
        // `compiler`: the parts of this toolchain that a cached result depends
        // on, whether results are kept, and active runtime compiler flags.
        "compiler" => whole(r).and_then(|()| {
            let mut out = Writer::default();
            out.str(hd_program::COMPILER);
            out.hash(hd_program::STD_HASH);
            out.hash(crate::selfhost::programs()?.hash(hd_program::HD)?);
            let verify = std::env::var_os("HD_VERIFY").is_some();
            let wat = build::writes_text();
            let profile = hd_run::profiled();
            let keeps = !(verify || wat || profile);
            out.u8(u8::from(keeps));
            let flags = u8::from(verify)
                | (u8::from(wat) << 1)
                | (u8::from(profile) << 2)
                | (u8::from(cfg!(debug_assertions)) << 3)
                | (u8::from(hd_base::trace::on()) << 4)
                // `COMP_BOOTSTRAP` of `pkg.driver.request`: hd's own build.
                | (u8::from(std::env::var_os("HD_BOOTSTRAP").is_some()) << 5)
                | (u8::from(hd_base::work::on()) << 6);
            out.u8(flags);
            Ok(out.bytes)
        }),
        "open image" => build::open_image(r),
        // What goes in an executable beside its program.
        "own programs" => whole(r).and_then(|()| crate::engine::in_process::own_programs()),
        "own images" => {
            let served = flag(r);
            whole(r).and_then(|()| crate::engine::in_process::own_images(served))
        }
        "test package" => test_cmd::handed(r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    }
}

/// On Windows, nothing: NTFS logs a directory's changes in its metadata
/// journal, and a directory handle opened to read cannot be flushed. `SQLite`
/// skips the directory sync there too.
fn sync_dir(path: &str) -> std::io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    std::fs::File::open(path)?.sync_all()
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
pub(crate) fn module(r: &mut Reader<'_>) -> Result<build::Module, String> {
    build::kept().take(number(r))
}

/// The number of a kept handle.
pub(crate) fn number(r: &mut Reader<'_>) -> usize {
    usize::try_from(r.u64()).unwrap_or(usize::MAX)
}

pub(crate) fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

pub(crate) fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    flag(r).then(|| r.str())
}

pub(crate) fn strings(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| r.str().to_owned()).collect()
}

pub(crate) fn put_text(out: &mut Writer, text: Option<&str>) {
    out.u8(text.is_some().into());
    if let Some(text) = text {
        out.str(text);
    }
}

pub(crate) fn put_texts<T: AsRef<str>>(out: &mut Writer, texts: &[T]) {
    out.len_of(texts);
    for text in texts {
        out.str(text.as_ref());
    }
}

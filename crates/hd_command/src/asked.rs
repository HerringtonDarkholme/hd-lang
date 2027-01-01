//! What a command of the program `hd` asks of the driver, which is in Rust
//! until pieces 15 to 17 of #3384 are done (`selfhost/src/command/compile.hd`
//! says what each job holds). Each job is a command's whole compile. The
//! program reads the command line and words the report.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::sync::{Arc, Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, Recent};
use hd_driver::diagnostics::encode;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{CachePlace, CheckOutput, Goal, Packages};
use hd_project::MemorySources;

use crate::check_cmd::{CMD_EXAMPLES, CMD_GRANTED};
use crate::repl::Desk;
use crate::{check_cmd, disk, executor, lock, stdlib, test_cmd, test_run, with_host};

pub(crate) mod build;
mod durable;
pub(crate) mod run;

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

/// What the runs of an `hd lsp` session leave for the next ones.
#[derive(Default)]
struct IdeSession {
    /// The cache entries the last two requests read or wrote, so a request
    /// reads from memory what the one before read from disk.
    recent: Recent,
    /// The last completion's run, and the last other one, each with its
    /// project.
    completed: Option<(String, Answered)>,
    refers: Option<(String, Answered)>,
}

static IDE: Mutex<Option<IdeSession>> = Mutex::new(None);

fn ide<T>(run: impl FnOnce(&mut IdeSession) -> T) -> T {
    run(lock(&IDE).get_or_insert_with(IdeSession::default))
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

/// How a job runs: inline on the launcher's thread when it compiles nothing
/// and reads no large file, or on a worker thread otherwise so other tasks
/// keep running.
pub(crate) enum Dispatch {
    Now(Result<Vec<u8>, String>),
    Later(Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>),
}

/// Dispatches `job` inline or onto a worker thread, right where each job is
/// handled. `desk` has the program's session of a REPL.
pub(crate) fn dispatch(job: Vec<u8>, desk: Arc<Desk>) -> Dispatch {
    let mut r = Reader::new(&job);
    let kind = r.str();
    let inline = match kind {
        // Pure in-memory or bounded metadata/stat jobs: compile nothing, read
        // no large file, and never block on another process or lock.
        "std" => Dispatch::Now(whole(&r).and_then(|()| {
            let place = stdlib::place()?;
            let mut out = Writer::default();
            out.str(&place.root.to_string_lossy());
            out.str(&place.manifest.to_string_lossy());
            out.str(place.remedy);
            out.hash(hd_driver::NATIVE_STD_HASH);
            Ok(out.bytes)
        })),
        // `hd`: the path of this program, which hashes it: it is the runner too.
        "hd" => Dispatch::Now(whole(&r).map(|()| {
            let hd = std::env::current_exe().unwrap_or_default();
            let mut out = Writer::default();
            out.str(&hd.to_string_lossy());
            out.bytes
        })),
        "paths" => Dispatch::Now(build::paths(&mut r)),
        "prebuilt" => build::dispatch_prebuilt(&mut r),
        "exec" => run::dispatch_exec(&mut r),
        _ => Dispatch::Later(Box::new(move || {
            let mut r = Reader::new(&job);
            let kind = r.str();
            match without_stages_threaded(kind, &mut r) {
                Some(answer) => answer,
                None => with_stages().and_then(|()| compiled(kind, r, &desk)),
            }
        })),
    };
    match inline {
        Dispatch::Now(answer) => Dispatch::Now(finish(answer)),
        Dispatch::Later(wait) => Dispatch::Later(Box::new(move || finish(wait()))),
    }
}

/// A std that cannot be read fails the command, whatever a job found.
fn finish(answer: Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    let unread = stdlib::errors();
    if unread.is_empty() {
        answer
    } else {
        Err(unread.join("\n"))
    }
}

/// Has the driver run the compiler's stages, once.
fn with_stages() -> Result<(), String> {
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            // A unit test's driver has the embedded stages already.
            if cfg!(test) {
                return Ok(());
            }
            crate::selfhost::install()
        })
        .clone()
}

/// Threaded jobs that ask nothing of the compiler's stages, but write files,
/// copy large doc assets, probe Node, wait for the editor's session, or
/// `fsync` a directory, so they stay off the launcher thread.
fn without_stages_threaded(kind: &str, r: &mut Reader<'_>) -> Option<Result<Vec<u8>, String>> {
    Some(match kind {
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
        // Forgets the project `root`, which has no open document. It waits for an
        // analysis, which holds the editor's session while it compiles.
        "close" => {
            let root = r.str();
            whole(r).map(|()| {
                ide(|s| {
                    s.completed.take_if(|(of, _)| of == root);
                    s.refers.take_if(|(of, _)| of == root);
                });
                Vec::new()
            })
        }
        "write" => build::write(r),
        "node" => crate::node::site(r),
        "sync-dir" => {
            let path = r.str().to_owned();
            whole(r).and_then(|()| {
                hd_run::durable::files::sync_dir(std::path::Path::new(&path))
                    .map(|()| Vec::new())
                    .map_err(|e| e.to_string())
            })
        }
        _ => return None,
    })
}

/// The answer to a job of the compiler.
fn compiled(kind: &str, mut r: Reader<'_>, desk: &Desk) -> Result<Vec<u8>, String> {
    match kind {
        "flags" => check_cmd::flags(&mut r),
        "check" => deep(check_cmd::check, r.rest()),
        "test kept" => test_cmd::kept(&mut r),
        "test programs" => deep(test_cmd::programs, r.rest()),
        "test keep" => test_cmd::keep(&mut r),
        "test classes" => test_cmd::classes(&mut r),
        "test frames" => deep(test_cmd::frames, r.rest()),
        "test run" => test_run::here(&mut r),
        "test node" => test_run::on_node(&mut r),
        "tested" => test_run::tested(&mut r),
        "test source" => test_cmd::source(&mut r),
        "doc" => deep(
            |r| whole(&r).and_then(|()| check_cmd::check_std()),
            r.rest(),
        ),
        "examples" => ide_examples(&mut r),
        "analyze" => ide_analyze(&mut r),
        "source" => ide_source(&mut r),
        "session" => {
            let (engine, terminal) = (build::engine(&mut r)?, flag(&mut r));
            let program = taken(&mut r)?;
            whole(&r).and_then(|()| desk.open(engine, terminal, program))
        }
        "repl" => desk.answer(r.rest().to_vec()),
        // `compiler`: the parts of this toolchain that a cached result depends
        // on, and whether results are kept. `HD_VERIFY` asks for the checks of
        // a build, `HD_WAT` for its text and `HD_PROFILE` for the names of its
        // functions.
        "compiler" => whole(&r).and_then(|()| {
            let std = stdlib::library()?;
            let mut out = Writer::default();
            out.str(&hd_driver::compiler());
            out.hash(std.hash);
            out.hash(crate::selfhost::stage_hash(hd_stages::Program::Hd)?);
            let asked = std::env::var_os("HD_VERIFY").is_some()
                || build::writes_text()
                || hd_run::NativeProfiler::from_env().is_some();
            out.u8(u8::from(!asked));
            Ok(out.bytes)
        }),
        "found" => cache_found(&mut r),
        "keep" => cache_keep(&mut r),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "granted" => granted(&mut r),
        "module" => deep(build::module, r.rest()),
        "package" => deep(build::package, r.rest()),
        "native" => build::native(&mut r),
        "resume" => durable::resume(&mut r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    }
}

/// `found`: what the cache has at each of the places that the job names (#1510).
///
/// cost: one lookup for each result.
fn cache_found(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let places: Vec<_> = (0..r.count()).map(|_| place(r)).collect();
    whole(r)?;
    let store = crate::last_store();
    let mut out = Writer::default();
    out.len_of(&places);
    for place in places {
        let bytes = place.read(&store);
        out.u8(bytes.is_some().into());
        if let Some(bytes) = bytes {
            out.blob(&bytes);
        }
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

/// `keep`: keeps each result (#1510), unless a file of the program that it is
/// made of changed since it was loaded.
///
/// cost: one entry for each result.
fn cache_keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let results: Vec<_> = (0..r.count())
        .map(|_| {
            let place = place(r);
            let of = flag(r).then(|| number(r));
            (place, of, r.blob())
        })
        .collect();
    whole(r)?;
    let store = crate::last_store();
    for (place, of, bytes) in results {
        let changed = match of {
            Some(of) => build::kept().program(of)?.changed(),
            None => false,
        };
        if !changed {
            place.write(&store, bytes);
        }
    }
    crate::publish_last(store);
    Ok(Vec::new())
}

/// What the packages of each program that is loaded say of their host traits
/// (`selfhost/src/graph/owners.hd`), by which `hd` knows the C libraries that
/// an application grants and fetches only those (`cli.host.c.asset.*`), or the
/// reports that stop the check.
///
/// cost: one metadata-only check of each package's interfaces in `driver_stage`.
fn granted(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let programs = disk::read_programs(r)?;
    whole(r)?;
    let mut owners: Vec<Vec<u8>> = Vec::new();
    for program in programs {
        let program = program?;
        let store = crate::last_store();
        let packages = Packages {
            c_tables: false,
            grants: None,
            check_output: CheckOutput::Diagnostics,
            ..program.packages()
        };
        let res = with_host(program.std, &program.sources, &store, executor(), |host| {
            hd_driver::run_cmd(
                host,
                &program.package,
                &packages,
                &Goal::Analyze,
                CMD_GRANTED,
                &[],
            )
        });
        crate::publish_last(store);
        let (reply, _) = match res {
            Ok(ok) => ok,
            Err(diag) => return Ok(encode(&[*diag])),
        };
        match reply.split_first() {
            Some((0, reports)) => return Ok(reports.to_vec()),
            Some((1, blob)) => owners.push(blob.to_vec()),
            _ => return Err("the granted stage result does not read".to_owned()),
        }
    }
    let mut out = Writer { bytes: encode(&[]) };
    out.len_of(&owners);
    for b in &owners {
        out.bytes.extend_from_slice(b);
    }
    Ok(out.bytes)
}

/// The front stage's answer to an `hd lsp` query about the project `root`,
/// which is `program` with the texts of its open documents.
fn ide_analyze(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let program = program(r)?;
    let (root, kind) = (r.str(), r.u8());
    let (file, offset) = (r.str().to_owned(), r.u32());
    let open: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let query = Query {
        file,
        offset,
        ask: ask_of(kind)?,
    };
    let answer = ide(|session| {
        // Answer first, then publish (`crates/hd_cache/DESIGN.md` §5.4): the
        // entries reach the disk on a thread of their own.
        let store = crate::disk_store();
        let ran = {
            let recent = session.recent.over(&store);
            let complete = query.ask == Ask::Complete;
            let ran = with_host(program.std, &program.sources, &recent, executor(), |host| {
                analyze(host, &program.package, program.packages(), &open, query)
            });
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
        ran
    });
    let mut out = Writer::default();
    out.blob(&answer);
    Ok(out.bytes)
}

/// What the names of the doc examples mean: `texts`, their programs by path,
/// are checked with `program`, or std, and the front stage says what each name
/// in them refers to. It gives the module of each program, and that answer
/// (`selfhost/src/ide/wire.hd`).
fn ide_examples(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let mut program = taken(r)?;
    let texts: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let mut alone = MemorySources::default();
    let (std, sources, name, mut packages): (_, &dyn hd_project::SourceSet, _, _) =
        if let Some(program) = &mut program {
            // No test is documented, and no task.
            program.only_program("");
            for (path, text) in &texts {
                program.sources.add_synthetic(path, text);
            }
            (
                program.std,
                &program.sources,
                &*program.package,
                program.packages(),
            )
        } else {
            // std's are the tests of a package that holds nothing else.
            alone.insert("src/lib.hd", "");
            for (path, text) in &texts {
                alone.insert(path, text);
            }
            (stdlib::library()?, &alone, "stddoc", Packages::default())
        };
    packages.grants = None;
    packages.check_output = CheckOutput::Diagnostics;
    let mut extra = Writer::default();
    extra.len_of(&texts);
    for (path, _) in &texts {
        extra.str(path);
    }
    let store = crate::last_store();
    let res = with_host(std, sources, &store, executor(), |host| {
        hd_driver::run_cmd(
            host,
            name,
            &packages,
            &Goal::CheckTests,
            CMD_EXAMPLES,
            &extra.bytes,
        )
    });
    crate::publish_last(store);
    Ok(res.map_or_else(|_| vec![0; texts.len() + 4], |(reply, _)| reply))
}

/// The file of the module `module` in the last run of `root` that asked for a
/// completion, or for something else: a byte that says whether there is one,
/// its name, and its text.
fn ide_source(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, module, completed) = (r.str(), r.str(), flag(r));
    whole(r)?;
    let mut out = Writer::default();
    ide(|session| {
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
        out.str(text);
    });
    Ok(out.bytes)
}

/// Where the cache has a result.
pub(crate) fn place(r: &mut Reader<'_>) -> CachePlace {
    let (toolchain, key) = (r.hash(), r.hash());
    CachePlace::new(toolchain, key, flag(r))
}

/// Where to keep what a job makes, if anywhere.
pub(crate) fn maybe_place(r: &mut Reader<'_>) -> Option<CachePlace> {
    flag(r).then(|| place(r))
}

/// Keeps `bytes`, which a job made of `program`, unless a file of it changed.
pub(crate) fn cache_put(
    place: Option<CachePlace>,
    program: &disk::Program,
    store: &dyn CacheStore,
    bytes: &[u8],
) {
    if let Some(place) = place.filter(|_| !program.changed()) {
        place.write(store, bytes);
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
#[cfg(feature = "native")]
pub(crate) fn module(r: &mut Reader<'_>) -> Result<build::Module, String> {
    build::kept().take(number(r))
}

/// The number of a program that later jobs name too.
pub(crate) fn number(r: &mut Reader<'_>) -> usize {
    usize::try_from(r.u64()).unwrap_or(usize::MAX)
}

/// The program of a number.
pub(crate) fn loaded(at: usize) -> Result<disk::Program, String> {
    let program = build::kept().program(at)?;
    Ok(Arc::unwrap_or_clone(program))
}

/// Forgets a program, whose number then names nothing.
pub(crate) fn forget(at: usize) {
    drop(build::kept().take_program(at));
}

/// The program that a job names, which nothing names after it.
pub(crate) fn program(r: &mut Reader<'_>) -> Result<disk::Program, String> {
    build::kept().take_program(number(r))
}

/// The same, or none.
pub(crate) fn taken(r: &mut Reader<'_>) -> Result<Option<disk::Program>, String> {
    flag(r).then(|| program(r)).transpose()
}

/// Runs `job` on the fields of a job, `holds`, on a stack that a build needs.
fn deep(
    job: impl FnOnce(Reader<'_>) -> Result<Vec<u8>, String> + Send,
    holds: &[u8],
) -> Result<Vec<u8>, String> {
    std::thread::scope(|scope| {
        // cost: one thread for each such job.
        let ran = std::thread::Builder::new()
            .stack_size(hd_driver::sched::pool::WORKER_STACK)
            .spawn_scoped(scope, || job(Reader::new(holds)))
            .map_err(|e| e.to_string())?;
        let answer = hd_base::work::uncounted(|| ran.join());
        answer.map_err(|_| "the compiler failed".to_owned())?
    })
}

/// The `--jobs` of a command line, which is this process's from now on.
pub(crate) fn set_jobs(r: &mut Reader<'_>) {
    let jobs = r.u64();
    if jobs > 0 {
        crate::set_jobs(usize::try_from(jobs).unwrap_or(usize::MAX));
    }
}

/// A Wasm target by its name.
pub(crate) fn target(name: &str) -> Result<hd_driver::WasmTarget, String> {
    hd_driver::WasmTarget::parse(name).ok_or_else(|| format!("internal: no target {name}"))
}

pub(crate) fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

pub(crate) fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    flag(r).then(|| r.str())
}

pub(crate) fn text_owned(r: &mut Reader<'_>) -> Option<String> {
    text(r).map(str::to_owned)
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

//! Driver bridge for `selfhost/src/bin/hd.hd` (`selfhost/src/command/compile.hd`):
//! dispatches compiler jobs, manages cache lookups/stores, IDE/LSP & doc-example
//! analysis, embedded doc assets, and host-grant queries.

use std::sync::{Arc, Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, Recent};
use hd_driver::diagnostics::encode;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{CachePlace, Packages};
use hd_project::MemorySources;

use crate::repl::Desk;
use crate::{check_cmd, disk, executor, lock, stdlib, test_cmd, test_run, with_host};

pub(crate) mod build;
mod durable;
pub(crate) mod run;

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

const DOC_TEMPLATES: [(&str, &str); 30] = doc_templates!(
    "allcode" "arrow" "block" "declaration" "detail" "directory" "enum" "example" "fn" "folder"
    "github" "group" "heading" "intro" "item" "kinds" "member" "methods" "module" "nav" "outline"
    "page" "reading" "repository" "separator" "split" "struct" "symbol" "trait" "type"
);

#[derive(Default)]
struct IdeSession {
    recent: Recent,
    completed: Option<(String, Answered)>,
    refers: Option<(String, Answered)>,
}

static IDE: Mutex<Option<IdeSession>> = Mutex::new(None);

fn ide<T>(f: impl FnOnce(&mut IdeSession) -> T) -> T {
    f(lock(&IDE).get_or_insert_with(IdeSession::default))
}

pub(crate) fn ask_of(kind: u8) -> Result<Ask, String> {
    match kind {
        0 => Ok(Ask::Refers),
        1 => Ok(Ask::Uses),
        2 => Ok(Ask::Complete),
        _ => Err(format!("no question {kind}")),
    }
}

pub(crate) fn answer(job: &[u8], desk: &Desk) -> Result<Vec<u8>, String> {
    static READY: OnceLock<Result<(), String>> = OnceLock::new();
    READY
        .get_or_init(|| {
            if cfg!(test) {
                Ok(())
            } else {
                crate::selfhost::install()
            }
        })
        .clone()?;
    let mut r = Reader::new(job);
    let answer = match r.str() {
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
        "std" => whole(&r).and_then(|()| {
            let place = stdlib::place()?;
            let mut out = Writer::default();
            out.str(&place.root.to_string_lossy());
            out.str(&place.manifest.to_string_lossy());
            out.str(place.remedy);
            out.hash(hd_driver::NATIVE_STD_HASH);
            Ok(out.bytes)
        }),
        "doc" => deep(
            |r| whole(&r).and_then(|()| check_cmd::check_std()),
            r.rest(),
        ),
        "examples" => ide_examples(&mut r),
        "page-files" => whole(&r).map(|()| {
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
        "analyze" => ide_analyze(&mut r),
        "source" => ide_source(&mut r),
        "close" => {
            let root = r.str();
            whole(&r).map(|()| {
                ide(|s| {
                    s.completed.take_if(|(of, _)| of == root);
                    s.refers.take_if(|(of, _)| of == root);
                });
                Vec::new()
            })
        }
        "session" => {
            let (engine, terminal) = (build::engine(&mut r)?, flag(&mut r));
            let program = taken(&mut r)?;
            whole(&r).and_then(|()| desk.open(engine, terminal, program))
        }
        "repl" => desk.answer(r.rest().to_vec()),
        "compiler" => whole(&r).and_then(|()| {
            let std = stdlib::library()?;
            let mut out = Writer::default();
            out.str(&hd_driver::compiler());
            out.hash(std.hash);
            out.hash(crate::selfhost::stage_hash(hd_stages::Program::Hd)?);
            let uncached = std::env::var_os("HD_VERIFY").is_some()
                || build::writes_text()
                || hd_run::NativeProfiler::from_env().is_some();
            out.u8(u8::from(!uncached));
            Ok(out.bytes)
        }),
        "found" => cache_found(&mut r),
        "keep" => cache_keep(&mut r),
        "programs" => build::programs(&mut r),
        "single" => build::single(&mut r),
        "granted" => granted(&mut r),
        "module" => deep(build::module, r.rest()),
        "package" => deep(build::package, r.rest()),
        "write" => build::write(&mut r),
        "native" => build::native(&mut r),
        "prebuilt" => build::prebuilt(&mut r),
        "paths" => build::paths(&mut r),
        "node" => crate::node::site(&mut r),
        "hd" => whole(&r).map(|()| {
            let mut w = Writer::default();
            w.str(
                &std::env::current_exe()
                    .unwrap_or_default()
                    .to_string_lossy(),
            );
            w.bytes
        }),
        "exec" => run::exec(&mut r),
        "runs" => durable::list(&mut r),
        "cancel" => durable::cancel(&mut r),
        "pinned" => durable::pinned(&mut r),
        "resume" => durable::resume(&mut r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    };
    let unread = stdlib::errors();
    if unread.is_empty() {
        answer
    } else {
        Err(unread.join("\n"))
    }
}

fn cache_found(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let places: Vec<_> = (0..r.count()).map(|_| place(r)).collect();
    whole(r)?;
    let store = crate::last_store();
    let mut out = Writer::default();
    out.len_of(&places);
    for p in places {
        let bytes = p.read(&store);
        out.u8(bytes.is_some().into());
        if let Some(bytes) = bytes {
            out.blob(&bytes);
        }
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

fn cache_keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let results: Vec<_> = (0..r.count())
        .map(|_| (place(r), flag(r).then(|| number(r)), r.blob()))
        .collect();
    whole(r)?;
    let store = crate::last_store();
    for (p, of, bytes) in results {
        if !of.map_or(Ok(false), |id| {
            Ok::<_, String>(build::kept().program(id)?.changed())
        })? {
            p.write(&store, bytes);
        }
    }
    crate::publish_last(store);
    Ok(Vec::new())
}

fn granted(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let programs = disk::read_programs(r)?;
    whole(r)?;
    let mut owners = Vec::new();
    for program in programs {
        let program = program?;
        let store = crate::last_store();
        let packages = Packages {
            c_tables: false,
            grants: None,
            ..program.packages()
        };
        let (output, said) = with_host(program.std, &program.sources, &store, executor(), |host| {
            hd_driver::package_hosts(host, &program.package, &packages)
        });
        crate::publish_last(store);
        if output.diags.has_errors() {
            return Ok(encode(&output.reports));
        }
        owners.push(said);
    }
    let mut out = Writer { bytes: encode(&[]) };
    out.len_of(&owners);
    for said in &owners {
        out.blob(said);
    }
    Ok(out.bytes)
}

fn ide_analyze(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let program = program(r)?;
    let (root, kind, file, offset) = (r.str(), r.u8(), r.str().to_owned(), r.u32());
    let open: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let query = Query {
        file,
        offset,
        ask: ask_of(kind)?,
    };
    let answer = ide(|s| {
        let store = crate::disk_store();
        let answer = {
            let recent = s.recent.over(&store);
            let complete = query.ask == Ask::Complete;
            let ran = with_host(program.std, &program.sources, &recent, executor(), |host| {
                analyze(host, &program.package, program.packages(), &open, query)
            });
            let slot = if complete {
                &mut s.completed
            } else {
                &mut s.refers
            };
            slot.insert((root.to_owned(), ran)).1.answer.clone()
        };
        s.recent.turn();
        crate::join_publishing();
        crate::publish_behind(store);
        answer
    });
    let mut out = Writer::default();
    out.blob(&answer);
    Ok(out.bytes)
}

fn ide_examples(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let mut program = taken(r)?;
    let texts: Vec<_> = (0..r.count()).map(|_| (r.str(), r.str())).collect();
    whole(r)?;
    let mut alone = MemorySources::default();
    let (std, sources, name, packages): (_, &dyn hd_project::SourceSet, _, _) =
        if let Some(p) = &mut program {
            p.only_program("");
            for (path, text) in &texts {
                p.sources.add_synthetic(path, text);
            }
            (p.std, &p.sources, &*p.package, p.packages())
        } else {
            alone.insert("src/lib.hd", "");
            for (path, text) in &texts {
                alone.insert(path, text);
            }
            (stdlib::library()?, &alone, "stddoc", Packages::default())
        };
    let store = crate::last_store();
    let query = Query {
        file: "tests/$doc".to_owned(),
        offset: 0,
        ask: Ask::Annotate,
    };
    let ran = with_host(std, sources, &store, executor(), |host| {
        analyze(host, name, packages, &[], query)
    });
    crate::publish_last(store);
    let modules: hd_base::HashMap<&str, &str> = ran.modules().collect();
    let mut out = Writer::default();
    for (path, _) in &texts {
        put_text(&mut out, modules.get(path).copied());
    }
    out.blob(&ran.answer);
    Ok(out.bytes)
}

fn ide_source(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, module, completed) = (r.str(), r.str(), flag(r));
    whole(r)?;
    let mut out = Writer::default();
    ide(|s| {
        let ran = if completed { &s.completed } else { &s.refers };
        match ran
            .as_ref()
            .filter(|(of, _)| of == root)
            .and_then(|(_, ran)| ran.file(module))
        {
            Some((file, text)) => {
                out.u8(1);
                out.str(file);
                out.str(text);
            }
            None => out.u8(0),
        }
    });
    Ok(out.bytes)
}

pub(crate) fn place(r: &mut Reader<'_>) -> CachePlace {
    CachePlace::new(r.hash(), r.hash(), flag(r))
}

pub(crate) fn maybe_place(r: &mut Reader<'_>) -> Option<CachePlace> {
    flag(r).then(|| place(r))
}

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

pub(crate) fn whole(r: &Reader<'_>) -> Result<(), String> {
    if r.ok() && r.at_end() {
        Ok(())
    } else {
        Err("a malformed job for the compiler".to_owned())
    }
}

#[cfg(feature = "wasmtime")]
pub(crate) fn module(r: &mut Reader<'_>) -> Result<build::Module, String> {
    build::kept().take(number(r))
}

pub(crate) fn number(r: &mut Reader<'_>) -> usize {
    usize::try_from(r.u64()).unwrap_or(usize::MAX)
}

pub(crate) fn loaded(at: usize) -> Result<disk::Program, String> {
    Ok(Arc::unwrap_or_clone(build::kept().program(at)?))
}

pub(crate) fn forget(at: usize) {
    drop(build::kept().take_program(at));
}

pub(crate) fn program(r: &mut Reader<'_>) -> Result<disk::Program, String> {
    build::kept().take_program(number(r))
}

pub(crate) fn taken(r: &mut Reader<'_>) -> Result<Option<disk::Program>, String> {
    flag(r).then(|| program(r)).transpose()
}

fn deep(
    job: impl FnOnce(Reader<'_>) -> Result<Vec<u8>, String> + Send,
    holds: &[u8],
) -> Result<Vec<u8>, String> {
    std::thread::scope(|scope| {
        let ran = std::thread::Builder::new()
            .stack_size(hd_driver::sched::pool::WORKER_STACK)
            .spawn_scoped(scope, || job(Reader::new(holds)))
            .map_err(|e| e.to_string())?;
        hd_base::work::uncounted(|| ran.join()).map_err(|_| "the compiler failed".to_owned())?
    })
}

pub(crate) fn set_jobs(r: &mut Reader<'_>) {
    let jobs = r.u64();
    if jobs > 0 {
        crate::set_jobs(usize::try_from(jobs).unwrap_or(usize::MAX));
    }
}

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

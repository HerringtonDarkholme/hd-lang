//! What a command of the program `hd` asks of the host and the compiler
//! (`selfhost/src/command/compile.hd` says what each job holds).
//!
//! All compiler work routes through two generic `DriverHost` RPCs:
//! - `"driver"`: one raw coordinator run over `hd_driver::host::run_raw`,
//!   depositing built `.wasm` artifacts directly from `BlobArena` into
//!   [`build::Kept`] or [`crate::test_cmd::Package`] with zero copy across
//!   `hd.wasm`.
//! - `"driver-batch"`: a DAG of raw coordinator runs executed in parallel via
//!   `hd_driver::sched::pool::run_pool`.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, Recent};
use hd_driver::sched::pool::{After, Jobs};
use hd_driver::{CachePlace, Host, WasmTarget, host};
use hd_project::{MemorySources, SourceEntry, SourceSet};

use crate::disk::DiskSources;
use crate::repl::Desk;
use crate::{Wall, lock, stdlib, test_cmd, test_run};

pub(crate) mod build;
mod durable;
pub(crate) mod run;

/// Trailing `driver_stage.hd` tag for command-mode driver jobs (`CMD = b'c'`).
const CMD_TAG: u8 = b'c';

/// `SetRef` wire tags mirrored in `selfhost/src/driver/request.hd`.
const SET_REGISTERED: u8 = 0;
const SET_STD: u8 = 1;
const SET_MEM: u8 = 2;

/// `"driver"` sink tags mirrored in `selfhost/src/driver/request.hd`.
const SINK_RAW: u8 = 0;
const SINK_ARTIFACT: u8 = 1;
const SINK_TEST_PUSH: u8 = 2;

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

/// In-memory recent cache overlay shared across sequential `hd lsp` requests
/// so each request reads from memory what the previous one wrote before
/// background publication finishes.
static IDE_RECENT: Mutex<Option<Recent>> = Mutex::new(None);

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
pub(crate) fn with_stages() -> Result<(), String> {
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
/// copy large doc assets, probe Node, or `fsync` a directory, so they stay off
/// the launcher thread.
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

/// The answer to a job of the compiler or kept handles.
fn compiled(kind: &str, mut r: Reader<'_>, desk: &Desk) -> Result<Vec<u8>, String> {
    match kind {
        "driver" => deep(driver_one, r.rest()),
        "driver-batch" => deep(driver_batch, r.rest()),
        "sets" => build::sets(&mut r),
        "single" => build::single(&mut r),
        "test begin" => test_cmd::begin(&mut r),
        "test kept" => test_cmd::kept(&mut r),
        "test keep" => test_cmd::keep(&mut r),
        "test classes" => test_cmd::classes(&mut r),
        "test frames" => deep(test_cmd::frames, r.rest()),
        "test run" => test_run::here(&mut r),
        "test node" => test_run::on_node(&mut r),
        "tested" => test_run::tested(&mut r),
        "session" => {
            let (engine, terminal) = (build::engine(&mut r)?, flag(&mut r));
            let set_ids: Vec<usize> = (0..r.count()).map(|_| number(&mut r)).collect();
            whole(&r).and_then(|()| desk.open(engine, terminal, &set_ids))
        }
        "repl" => desk.answer(r.rest().to_vec()),
        // `compiler`: the parts of this toolchain that a cached result depends
        // on, whether results are kept, and active runtime compiler flags.
        "compiler" => whole(&r).and_then(|()| {
            let std = stdlib::library()?;
            let mut out = Writer::default();
            out.str(&hd_driver::compiler());
            out.hash(std.hash);
            out.hash(crate::selfhost::stage_hash(hd_stages::Program::Hd)?);
            let verify = std::env::var_os("HD_VERIFY").is_some();
            let wat = build::writes_text();
            let profile = hd_run::NativeProfiler::from_env().is_some();
            let keeps = !(verify || wat || profile);
            out.u8(u8::from(keeps));
            let flags = u8::from(verify)
                | (u8::from(wat) << 1)
                | (u8::from(profile) << 2)
                | (u8::from(cfg!(debug_assertions)) << 3)
                | (u8::from(hd_base::trace::on()) << 4);
            out.u8(flags);
            Ok(out.bytes)
        }),
        "found" => cache_found(&mut r),
        "keep" => cache_keep(&mut r),
        "native" => build::native(&mut r),
        "executable" => build::executable(&mut r),
        "resume" => durable::resume(&mut r),
        kind => Err(format!("the compiler has no job `{kind}`")),
    }
}

/// Resolved owned source sets backing one `DriverHost` run.
enum ResolvedSet {
    Disk(Arc<DiskSources>),
    DiskOwned(DiskSources),
    Std(&'static hd_driver::StandardLibrary),
    Mem(MemorySources),
}

impl ResolvedSet {
    fn as_set(&self) -> &dyn SourceSet {
        match self {
            Self::Disk(s) => &**s,
            Self::DiskOwned(s) => s,
            Self::Std(s) => *s,
            Self::Mem(s) => s,
        }
    }

    fn listed(&self) -> Vec<SourceEntry> {
        match self {
            Self::Std(_) => stdlib::listed().map_or_else(|_| Vec::new(), <[SourceEntry]>::to_vec),
            other => other.as_set().list(),
        }
    }
}

fn read_set_ref(r: &mut Reader<'_>, map_id: Option<&[usize]>) -> Result<ResolvedSet, String> {
    match r.u8() {
        SET_REGISTERED => {
            let raw_id = number(r);
            let id = match map_id {
                Some(table) => *table
                    .get(raw_id)
                    .ok_or_else(|| format!("invalid relative set index {raw_id}"))?,
                None => raw_id,
            };
            let library_only = flag(r);
            let partial = flag(r);
            let without = strings(r);
            let overlays: Vec<(String, Vec<u8>)> = (0..r.count())
                .map(|_| (r.str().to_owned(), r.blob().to_vec()))
                .collect();
            let base = build::kept().set(id)?;
            match base.with_modifications(library_only, partial, &without, &overlays) {
                Cow::Borrowed(_) => Ok(ResolvedSet::Disk(base)),
                Cow::Owned(modified) => Ok(ResolvedSet::DiskOwned(modified)),
            }
        }
        SET_STD => Ok(ResolvedSet::Std(stdlib::library()?)),
        SET_MEM => {
            let mut mem = MemorySources::default();
            for _ in 0..r.count() {
                let (path, bytes) = (r.str(), r.blob());
                mem.insert(path, &String::from_utf8_lossy(bytes));
            }
            Ok(ResolvedSet::Mem(mem))
        }
        other => Err(format!("unknown source set tag {other}")),
    }
}

fn read_set_refs(r: &mut Reader<'_>, map_id: Option<&[usize]>) -> Result<Vec<ResolvedSet>, String> {
    (0..r.count()).map(|_| read_set_ref(r, map_id)).collect()
}

/// Rewrites `SetRef::Registered(set_id)` handles into relative indices into
/// `pkg_set_ids` so cached `test frames` rebuild specs stay valid across
/// processes.
pub(crate) fn relativize_sets(sets_raw: &[u8], pkg_set_ids: &[usize]) -> Result<Vec<u8>, String> {
    let mut r = Reader::new(sets_raw);
    let mut w = Writer::default();
    let count = r.count();
    w.u32(u32::try_from(count).unwrap_or(u32::MAX));
    for _ in 0..count {
        let tag = r.u8();
        w.u8(tag);
        match tag {
            SET_REGISTERED => {
                let id = number(&mut r);
                let rel = pkg_set_ids
                    .iter()
                    .position(|&s| s == id)
                    .ok_or_else(|| format!("set {id} is not in the test package"))?;
                w.u64(rel as u64);
                w.u8(r.u8());
                w.u8(r.u8());
                let without = strings(&mut r);
                put_texts(&mut w, &without);
                let n = r.count();
                w.u32(u32::try_from(n).unwrap_or(u32::MAX));
                for _ in 0..n {
                    w.str(r.str());
                    w.blob(r.blob());
                }
            }
            SET_STD => {}
            SET_MEM => {
                let n = r.count();
                w.u32(u32::try_from(n).unwrap_or(u32::MAX));
                for _ in 0..n {
                    w.str(r.str());
                    w.blob(r.blob());
                }
            }
            other => return Err(format!("unknown source set tag {other}")),
        }
    }
    whole(&r)?;
    Ok(w.bytes)
}

/// A run of `driver_stage.hd` for a command ([`CMD_TAG`]).
pub(crate) struct CmdRun<'a> {
    pub(crate) sets: Vec<&'a dyn SourceSet>,
    pub(crate) listed: Vec<Vec<SourceEntry>>,
    pub(crate) target: WasmTarget,
    pub(crate) deltas: &'a [Arc<[u8]>],
    /// Whether the lines of its modules are wanted too, whatever `job` says.
    pub(crate) positions: bool,
    /// A `CmdReq` of `selfhost/src/driver/request.hd`.
    pub(crate) job: &'a [u8],
}

impl CmdRun<'_> {
    /// The run's answer, which is [`failure`]'s where the driver has none.
    pub(crate) fn go(&self, store: &dyn CacheStore) -> Result<host::RawDriverOut, String> {
        let std = stdlib::library()?;
        let toolchains = hd_driver::toolchains_for(self.target, std.hash);
        let std_wire = stdlib::pkg_wire()?;
        let std_id = std.identity();
        let none = MemorySources::default();
        let clock = Wall(Instant::now());
        let threads = crate::default_jobs();
        let host_env = Host {
            std,
            render_tir: &[],
            sources: &none,
            store,
            clock: &clock,
            executor: crate::executor_of(threads),
        };
        let extra: Vec<_> = std::iter::once(std_wire)
            .chain(self.deltas.iter().cloned())
            .collect();
        let mut out = host::run_raw(
            &host_env,
            toolchains,
            self.sets.clone(),
            self.listed.clone(),
            &extra,
            |ids| {
                let mut w = Writer::default();
                w.u32(ids[0]);
                w.u8(u8::from(std_id.is_some()));
                if let Some(id) = std_id {
                    w.hash(id);
                }
                w.len_of(&ids[1..]);
                for &id in &ids[1..] {
                    w.u32(id);
                }
                w.u8(u8::from(self.positions));
                w.u32(u32::try_from(threads).unwrap_or(1));
                w.hash(toolchains.front);
                w.hash(toolchains.bodies);
                w.hash(toolchains.program);
                w.bytes.extend_from_slice(self.job);
                w.u8(CMD_TAG);
                w.bytes
            },
        );
        if hd_base::trace::on() {
            for (kind, n) in &out.counters.misses {
                drop(hd_base::trace::span("made", || {
                    format!("count miss {kind} {n}")
                }));
            }
        }
        if let Some(reply) = no_answer(&out, std) {
            out.reply = reply;
        }
        Ok(out)
    }
}

/// Why the driver's answer does not count, if so: std cannot be read, a file
/// changed while it ran, or a stage ended.
fn no_answer(out: &host::RawDriverOut, std: &hd_driver::StandardLibrary) -> Option<Vec<u8>> {
    use hd_base::diag::Code;
    let bug = |stage: &str, what: &str| {
        let why = format!("the compiler hit a bug in stage {stage} ({what}); please report it");
        failure(Some(Code::UNSUPPORTED), &format!("internal-error: {why}"))
    };
    if out.std_err {
        let why = std.read_error().unwrap_or_else(|| {
            "std source could not be loaded; reinstall the release, or rebuild `hd_command` and repackage std".to_owned()
        });
        return Some(failure(Some(Code::INVALID_MANIFEST), &why));
    }
    if let Some(why) = &out.changed {
        return Some(failure(None, why));
    }
    if let Some((_, why)) = &out.stage_stop {
        return Some(bug(why.stage.name(), &why.what));
    }
    out.reply
        .is_empty()
        .then(|| bug("driver", "it gives no answer"))
}

/// The answer of a run that gives one error and nothing else, as `failure` of
/// `selfhost/src/driver/cmd.hd` writes it.
fn failure(code: Option<hd_base::diag::Code>, message: &str) -> Vec<u8> {
    use hd_driver::diagnostics::{Diag, encode};
    let mut reply = vec![0];
    reply.extend(encode(&[Diag::error(code, message)]));
    reply
}

/// A run that `hd` asks for (`put_run` of `selfhost/src/command/compile.hd`).
pub(crate) struct AskedRun {
    pub(crate) wide: bool,
    /// Whether it reads what the last runs for an editor wrote.
    recent: bool,
    sets: Vec<ResolvedSet>,
    /// The bytes that `sets` were read from.
    pub(crate) sets_raw: Vec<u8>,
    pub(crate) job: Vec<u8>,
}

impl AskedRun {
    fn read(r: &mut Reader<'_>) -> Result<AskedRun, String> {
        let (wide, recent) = (flag(r), flag(r));
        let start = r.pos();
        let sets = read_set_refs(r, None)?;
        let sets_raw = r.whole()[start..r.pos()].to_vec();
        Ok(AskedRun {
            wide,
            recent,
            sets,
            sets_raw,
            job: r.blob().to_vec(),
        })
    }

    /// A run that an earlier command kept, whose registered sets are places in
    /// `ids`.
    pub(crate) fn kept(
        wide: bool,
        sets_rel: &[u8],
        ids: &[usize],
        job: &[u8],
    ) -> Result<AskedRun, String> {
        let mut r = Reader::new(sets_rel);
        let sets = read_set_refs(&mut r, Some(ids))?;
        whole(&r)?;
        Ok(AskedRun {
            wide,
            recent: false,
            sets,
            sets_raw: Vec::new(),
            job: job.to_vec(),
        })
    }

    pub(crate) fn go(
        &self,
        positions: bool,
        store: &dyn CacheStore,
    ) -> Result<host::RawDriverOut, String> {
        CmdRun {
            sets: self.sets.iter().map(ResolvedSet::as_set).collect(),
            listed: self.sets.iter().map(ResolvedSet::listed).collect(),
            target: target_of(self.wide),
            deltas: &[],
            positions,
            job: &self.job,
        }
        .go(store)
    }
}

pub(crate) fn target_of(wide: bool) -> WasmTarget {
    if wide {
        WasmTarget::Wasm64
    } else {
        WasmTarget::Wasm32
    }
}

/// `"driver"`: runs one job of the driver and gives its answer to its sink
/// ([`SINK_RAW`], [`SINK_ARTIFACT`] or [`SINK_TEST_PUSH`]).
fn driver_one(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let (sink, meta) = (r.u8(), r.blob());
    let run = AskedRun::read(&mut r)?;
    whole(&r)?;
    if run.recent {
        let mut recent = lock(&IDE_RECENT);
        let recent = recent.get_or_insert_with(Recent::default);
        let store = crate::disk_store();
        let reply = run.go(false, &recent.over(&store))?.reply;
        recent.turn();
        crate::join_publishing();
        crate::publish_behind(store);
        return Ok(reply);
    }
    let store = crate::last_store();
    let answer = driver_sink(sink, meta, &run, &store);
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    answer
}

fn driver_sink(
    sink: u8,
    meta: &[u8],
    run: &AskedRun,
    store: &dyn CacheStore,
) -> Result<Vec<u8>, String> {
    match sink {
        SINK_RAW => Ok(run.go(false, store)?.reply),
        SINK_ARTIFACT => {
            let sink = build::ArtifactSink::read(meta)?;
            match sink.try_cached(store)? {
                Some(hit) => Ok(hit),
                None => sink.finish(run.go(false, store)?, store),
            }
        }
        SINK_TEST_PUSH => test_cmd::push_built(meta, run, run.go(false, store)?),
        other => Err(format!("unknown driver sink kind {other}")),
    }
}

/// One node in a `"driver-batch"` DAG: its runs, one after the other, each
/// with whether the works that wait for this one may start before it.
struct BatchWork {
    after: Vec<After>,
    runs: Vec<(bool, AskedRun)>,
}

/// `"driver-batch"`: runs a DAG of jobs of the driver with work 0 warming
/// shared entries alone and `works[1..]` running in parallel via
/// `hd_driver::sched::pool::run_pool`.
fn driver_batch(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let width = r.u32() as usize;
    let mut works = Vec::new();
    for _ in 0..r.count() {
        let after = (0..r.count())
            .map(|_| {
                let at = (r.u32() as usize).saturating_sub(1);
                if flag(&mut r) {
                    After::Done(at)
                } else {
                    After::Ready(at)
                }
            })
            .collect();
        let runs = (0..r.count())
            .map(|_| Ok((flag(&mut r), AskedRun::read(&mut r)?)))
            .collect::<Result<_, String>>()?;
        works.push(BatchWork { after, runs });
    }
    whole(&r)?;
    let store = crate::last_store();
    let found = run_batch(&works, width.min(crate::default_jobs()), &store)?;
    crate::publish_last(store);
    let mut out = Writer::default();
    out.len_of(&found);
    for bytes in found {
        out.bytes.extend(bytes);
    }
    Ok(out.bytes)
}

fn run_batch(
    works: &[BatchWork],
    threads: usize,
    store: &dyn CacheStore,
) -> Result<Vec<Vec<u8>>, String> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let results: Vec<Mutex<Result<Vec<Vec<u8>>, String>>> =
        works.iter().map(|_| Mutex::new(Ok(Vec::new()))).collect();
    let run_one = |at: usize, ready: &dyn Fn()| {
        let runs = works[at].runs.iter().map(|(signals, run)| {
            if *signals {
                ready();
            }
            Ok(run.go(false, store)?.reply)
        });
        *lock(&results[at]) = runs.collect();
    };
    if threads <= 1 {
        (0..works.len()).for_each(|at| run_one(at, &|| {}));
    } else {
        run_one(0, &|| {});
        let mut graph = Jobs::default();
        for work in &works[1..] {
            graph.add(&work.after);
        }
        hd_driver::sched::pool::run_pool(graph, threads, &|at, ready| run_one(at + 1, ready));
    }
    let mut all = Vec::new();
    for slot in results {
        let batch = slot
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)?;
        all.extend(batch);
    }
    Ok(all)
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

/// `keep`: keeps each result (#1510), unless a file of any source set it
/// depends on changed since it was loaded.
///
/// cost: one entry for each result.
fn cache_keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let results: Vec<_> = (0..r.count())
        .map(|_| {
            let place = place(r);
            let sets: Vec<usize> = (0..r.count()).map(|_| number(r)).collect();
            (place, sets, r.blob())
        })
        .collect();
    whole(r)?;
    let store = crate::last_store();
    for (place, sets, bytes) in results {
        let changed = sets.iter().any(|&id| set_changed(id));
        if !changed {
            place.write(&store, bytes);
        }
    }
    crate::publish_last(store);
    Ok(Vec::new())
}

/// Whether registered source set `id` saw a disk change when read.
pub(crate) fn set_changed(id: usize) -> bool {
    build::kept().set(id).is_ok_and(|s| s.changed())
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

/// The number of a kept handle.
pub(crate) fn number(r: &mut Reader<'_>) -> usize {
    usize::try_from(r.u64()).unwrap_or(usize::MAX)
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

pub(crate) fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

pub(crate) fn text<'a>(r: &mut Reader<'a>) -> Option<&'a str> {
    flag(r).then(|| r.str())
}

#[cfg(feature = "native")]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A run that ends in the middle gives a report, never nothing.
    #[test]
    fn a_run_whose_stage_ends_says_so() {
        let run = CmdRun {
            sets: Vec::new(),
            listed: Vec::new(),
            target: WasmTarget::Wasm32,
            deltas: &[],
            positions: false,
            // No mode has this number, so the driver stage panics.
            job: &[u8::MAX],
        };
        let out = run.go(&hd_cache::MemoryStore::default()).expect("a run");
        assert!(out.stage_stop.is_some());
        assert_eq!(out.reply.first(), Some(&0), "no result");
        let said = String::from_utf8_lossy(&out.reply);
        assert!(
            said.contains("internal-error: the compiler hit a bug in stage "),
            "{said}"
        );
    }
}

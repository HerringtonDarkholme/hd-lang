//! What a command of the program `hd` asks of the host and the compiler
//! (`selfhost/src/command/compile.hd` says what each job holds).
//!
//! All compiler work routes through three generic `DriverHost` RPCs:
//! - `"driver"`: one raw coordinator run over `hd_driver::host::run_raw`,
//!   depositing built `.wasm` artifacts directly from `BlobArena` into
//!   [`build::Kept`] or [`crate::test_cmd::Package`] with zero copy across
//!   `hd.wasm`.
//! - `"driver-batch"`: a DAG of raw coordinator runs executed in parallel via
//!   `hd_driver::sched::pool::run_pool`.
//! - `"driver-tool"`: batched skim-cached module inspection (`b'f'` flags,
//!   `b'e'` test program discovery) via `hd_base::syntax::modules`.
//!
//! cost: a job's bytes and its answer's, once each way.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use hd_base::Hash128;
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
        "driver" => deep(|mut r| driver_one(r.rest()), r.rest()),
        "driver-batch" => deep(driver_batch, r.rest()),
        "driver-tool" => driver_tool(&mut r),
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

/// Runs one command-mode `driver_stage.hd` (`CMD_TAG`) job over `run_raw`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_cmd_raw(
    sets: &[&dyn SourceSet],
    listed: Vec<Vec<SourceEntry>>,
    toolchain: Hash128,
    threads: usize,
    deltas: &[Arc<[u8]>],
    force_positions: bool,
    cmd_job: &[u8],
    store: &dyn CacheStore,
) -> Result<host::RawDriverOut, String> {
    let std = stdlib::library()?;
    let t32 = hd_driver::toolchains_for(WasmTarget::Wasm32, std.hash);
    let toolchains = if toolchain == t32.program {
        t32
    } else {
        hd_driver::toolchains_for(WasmTarget::Wasm64, std.hash)
    };
    let std_wire = stdlib::pkg_wire()?;
    let std_id = std.identity();
    let none = MemorySources::default();
    let clock = Wall(Instant::now());
    let host_env = Host {
        std,
        render_tir: &[],
        sources: &none,
        store,
        clock: &clock,
        executor: crate::executor_of(threads),
    };
    let mut extra = Vec::with_capacity(1 + deltas.len());
    extra.push(std_wire);
    extra.extend(deltas.iter().cloned());
    let out = host::run_raw(
        &host_env,
        toolchains,
        sets.to_vec(),
        listed,
        &extra,
        |ids| {
            let mut w = Writer {
                bytes: Vec::with_capacity(80 + deltas.len() * 4 + cmd_job.len()),
            };
            w.u32(ids[0]);
            w.u8(u8::from(std_id.is_some()));
            if let Some(id) = std_id {
                w.hash(id);
            }
            let delta_ids = &ids[1..];
            w.len_of(delta_ids);
            for &id in delta_ids {
                w.u32(id);
            }
            w.u8(u8::from(force_positions));
            w.u32(u32::try_from(threads).unwrap_or(1));
            w.hash(toolchains.front);
            w.hash(toolchains.bodies);
            w.hash(toolchains.program);
            w.bytes.extend_from_slice(cmd_job);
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
    let mode = cmd_job.first().copied().unwrap_or(0);
    if out.std_err {
        let msg = std.read_error().unwrap_or_else(|| {
            "std source could not be loaded; reinstall the release, or rebuild `hd_command` and repackage std".to_owned()
        });
        return Ok(failed_cmd_out(
            out,
            mode,
            Some(hd_base::diag::Code::INVALID_MANIFEST),
            &msg,
        ));
    }
    if let Some(why) = &out.changed {
        let why = why.clone();
        return Ok(failed_cmd_out(out, mode, None, &why));
    }
    if let Some((_, bug)) = &out.stage_stop {
        let msg = format!(
            "internal-error: the compiler hit a bug in stage {} ({}); please report it",
            bug.stage.name(),
            bug.what
        );
        return Ok(failed_cmd_out(
            out,
            mode,
            Some(hd_base::diag::Code::UNSUPPORTED),
            &msg,
        ));
    }
    Ok(out)
}

/// Synthesizes a mode-appropriate structured error reply when `DriverHost`
/// aborted before `cmd.hd` could produce one (e.g., corrupted std source or
/// mid-command disk modification).
fn failed_cmd_out(
    mut out: host::RawDriverOut,
    mode: u8,
    code: Option<hd_base::diag::Code>,
    message: &str,
) -> host::RawDriverOut {
    let report =
        hd_driver::diagnostics::encode(&[hd_driver::diagnostics::Diag::error(code, message)]);
    let mut w = Writer::default();
    match mode {
        // CMD_CHECK_ROLE
        0 => {
            w.u32(0); // modules_checked
            w.bytes.extend_from_slice(&report);
            w.u32(0); // files
            w.u32(0); // uses
            w.u32(0); // findings
            w.u32(0); // lint_reports
            w.u32(0); // texts
            w.u8(0); // links
        }
        // CMD_BUILD_MODULE
        1 => {
            w.blob(&report);
            w.u8(0); // clean
            w.u8(0); // has_module
        }
        // CMD_CHECK_PKG
        2 => {
            w.bytes.extend_from_slice(&report);
            w.u8(0); // has_c
        }
        // CMD_HOST_OWNERS
        3 => {
            w.bytes.extend_from_slice(&report);
        }
        // CMD_TEST_PROGRAM
        4 => {
            w.u32(1);
            w.u32(0);
            w.u32(0);
            w.str("");
            let mut mw = Writer::default();
            mw.u8(0); // opt_file
            mw.bytes.extend_from_slice(&report);
            mw.hash(Hash128(0));
            mw.hash(Hash128(0));
            mw.u32(0); // files
            mw.u32(0); // uses
            mw.u32(0); // cases
            mw.u32(0); // needs
            w.blob(&mw.bytes);
        }
        // CMD_IDE_ANALYZE
        5 => {
            w.blob(&[]);
            w.u32(0);
        }
        // CMD_REPL_BUILD
        _ => {
            w.u8(0);
            w.u32(0);
            w.u32(0);
            w.bytes.extend_from_slice(&report);
        }
    }
    out.reply = w.bytes;
    out
}

/// Re-runs a saved test program spec with `force_positions = true` for lazy
/// `test frames` line-table lookup.
pub(crate) fn run_test_frames(
    pkg_set_ids: &[usize],
    sets_rel: &[u8],
    toolchain: Hash128,
    cmd_job: &[u8],
    store: &dyn CacheStore,
) -> Result<host::RawDriverOut, String> {
    let mut sr = Reader::new(sets_rel);
    let resolved = read_set_refs(&mut sr, Some(pkg_set_ids))?;
    whole(&sr)?;
    let refs: Vec<&dyn SourceSet> = resolved.iter().map(ResolvedSet::as_set).collect();
    let listed: Vec<Vec<SourceEntry>> = resolved.iter().map(ResolvedSet::listed).collect();
    run_cmd_raw(
        &refs,
        listed,
        toolchain,
        crate::default_jobs(),
        &[],
        true,
        cmd_job,
        store,
    )
}

/// `"driver"`: runs one raw `DriverHost` job and applies its sink (`SINK_RAW`,
/// `SINK_ARTIFACT`, or `SINK_TEST_PUSH`).
fn driver_one(job: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = Reader::new(job);
    let sink_kind = r.u8();
    let sink_meta = r.blob();
    let toolchain = r.hash();
    let threads_raw = r.u32() as usize;
    let threads = if threads_raw == 0 {
        crate::default_jobs()
    } else {
        threads_raw
    };
    let use_recent = flag(&mut r);
    let sets_start = r.pos();
    let resolved = read_set_refs(&mut r, None)?;
    let sets_raw = &job[sets_start..r.pos()];
    let cmd_job = r.blob();
    whole(&r)?;

    if use_recent {
        let mut recent_guard = lock(&IDE_RECENT);
        let recent = recent_guard.get_or_insert_with(Recent::default);
        let store = crate::disk_store();
        let reply = {
            let over = recent.over(&store);
            let refs: Vec<&dyn SourceSet> = resolved.iter().map(ResolvedSet::as_set).collect();
            let listed: Vec<Vec<SourceEntry>> = resolved.iter().map(ResolvedSet::listed).collect();
            run_cmd_raw(
                &refs,
                listed,
                toolchain,
                threads,
                &[],
                false,
                cmd_job,
                &over,
            )?
            .reply
        };
        recent.turn();
        crate::join_publishing();
        crate::publish_behind(store);
        return Ok(reply);
    }

    let store = crate::last_store();
    let res = driver_one_in(
        sink_kind, sink_meta, toolchain, threads, &resolved, sets_raw, cmd_job, &store,
    );
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4).
    crate::publish_last(store);
    res
}

#[allow(clippy::too_many_arguments)]
fn driver_one_in(
    sink_kind: u8,
    sink_meta: &[u8],
    toolchain: Hash128,
    threads: usize,
    resolved: &[ResolvedSet],
    sets_raw: &[u8],
    cmd_job: &[u8],
    store: &dyn CacheStore,
) -> Result<Vec<u8>, String> {
    if sink_kind == SINK_ARTIFACT {
        let sink = build::ArtifactSink::read(sink_meta)?;
        if let Some(hit) = sink.try_cached(store)? {
            return Ok(hit);
        }
        let refs: Vec<&dyn SourceSet> = resolved.iter().map(ResolvedSet::as_set).collect();
        let listed: Vec<Vec<SourceEntry>> = resolved.iter().map(ResolvedSet::listed).collect();
        let out = run_cmd_raw(
            &refs,
            listed,
            toolchain,
            threads,
            &[],
            false,
            cmd_job,
            store,
        )?;
        return sink.finish(&out, store);
    }
    let refs: Vec<&dyn SourceSet> = resolved.iter().map(ResolvedSet::as_set).collect();
    let listed: Vec<Vec<SourceEntry>> = resolved.iter().map(ResolvedSet::listed).collect();
    let out = run_cmd_raw(
        &refs,
        listed,
        toolchain,
        threads,
        &[],
        false,
        cmd_job,
        store,
    )?;
    match sink_kind {
        SINK_RAW => Ok(out.reply),
        SINK_TEST_PUSH => test_cmd::push_built(sink_meta, toolchain, sets_raw, cmd_job, &out),
        other => Err(format!("unknown driver sink kind {other}")),
    }
}

/// One node in a `"driver-batch"` DAG.
struct BatchWork {
    after: Vec<After>,
    roles: Vec<BatchRole>,
}

struct BatchRole {
    signal_ready: bool,
    toolchain: Hash128,
    sets: Vec<ResolvedSet>,
    cmd_job: Vec<u8>,
}

/// `"driver-batch"`: runs a DAG of raw `DriverHost` coordinator jobs with work
/// 0 warming shared entries alone and `works[1..]` running in parallel via
/// `hd_driver::sched::pool::run_pool`.
fn driver_batch(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let width = r.u32() as usize;
    let works_count = r.count();
    let mut works = Vec::with_capacity(works_count);
    for _ in 0..works_count {
        let after: Vec<After> = (0..r.count())
            .map(|_| {
                let at = (r.u32() as usize).saturating_sub(1);
                if flag(&mut r) {
                    After::Done(at)
                } else {
                    After::Ready(at)
                }
            })
            .collect();
        let roles_count = r.count();
        let mut roles = Vec::with_capacity(roles_count);
        for _ in 0..roles_count {
            let signal_ready = flag(&mut r);
            let toolchain = r.hash();
            let sets = read_set_refs(&mut r, None)?;
            let cmd_job = r.blob().to_vec();
            roles.push(BatchRole {
                signal_ready,
                toolchain,
                sets,
                cmd_job,
            });
        }
        works.push(BatchWork { after, roles });
    }
    whole(&r)?;
    let store = crate::last_store();
    let threads = if width > 1 {
        width.min(crate::default_jobs())
    } else {
        1
    };
    let found = run_batch(&works, threads, &store)?;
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
    let role_threads = crate::default_jobs();
    let run_one = |at: usize, ready: &dyn Fn()| {
        let work = &works[at];
        let mut replies = Vec::with_capacity(work.roles.len());
        for role in &work.roles {
            if role.signal_ready {
                ready();
            }
            let refs: Vec<&dyn SourceSet> = role.sets.iter().map(ResolvedSet::as_set).collect();
            let listed: Vec<Vec<SourceEntry>> = role.sets.iter().map(ResolvedSet::listed).collect();
            match run_cmd_raw(
                &refs,
                listed,
                role.toolchain,
                role_threads,
                &[],
                false,
                &role.cmd_job,
                store,
            ) {
                Ok(out) => replies.push(out.reply),
                Err(why) => {
                    *lock(&results[at]) = Err(why);
                    return;
                }
            }
        }
        *lock(&results[at]) = Ok(replies);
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

/// `"driver-tool"`: batched skim-cached module inspection (`b'f'` source flags
/// or `b'e'` test-program discovery) served by `driver_stage.hd` (`MODULES`).
fn driver_tool(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let std = stdlib::library()?;
    let tc = hd_driver::toolchains_for(WasmTarget::Wasm32, std.hash).front;
    let count = r.count();
    let store = crate::last_store();
    let mut out = Writer::default();
    out.u32(u32::try_from(count).unwrap_or(u32::MAX));
    for _ in 0..count {
        let set = read_set_ref(r, None)?;
        let what = r.u8();
        let pkg_name = r.str();
        let rest = r.blob();
        let sources = set.as_set();
        let files = set.listed();
        let key = sources
            .identity()
            .map(|id| hd_cache::depfiles_key(tc, &format!("src:{:032x}", id.0)));
        let mut job = Writer::default();
        job.u8(what);
        job.u32(1);
        job.str(pkg_name);
        job.str(pkg_name);
        job.u8(0);
        job.u32(0);
        job.u32(0);
        job.u32(0);
        job.len_of(&files);
        for f in &files {
            job.str(&f.path);
        }
        for f in &files {
            job.hash(f.stamp);
        }
        job.u8(u8::from(sources.identity().is_some()));
        job.u8(u8::from(sources.partial()));
        job.bytes.extend_from_slice(rest);
        let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
            let asked = String::from_utf8_lossy(asked);
            match asked.split_once(' ').unwrap_or((&asked, "")) {
                ("skims", _) => key
                    .and_then(|k| CachePlace::new(tc, k, false).read(&store))
                    .unwrap_or_default(),
                (_, of) => of
                    .parse()
                    .ok()
                    .and_then(|k: usize| sources.read(&files.get(k)?.path))
                    .map_or_default(|b| String::from_utf8_lossy(&b).into_owned().into_bytes()),
            }
        })?;
        let mut ar = Reader::new(&ans);
        // Forward the tool's payload plus `files` paths, writing updated skim
        // records back to `store`.
        let payload_end = skip_tool_payload(what, &mut ar)?;
        let rows: Vec<&[u8]> = (0..ar.count()).map(|_| ar.blob()).collect();
        whole(&ar)?;
        if let Some(key) = key {
            for row in rows {
                CachePlace::new(tc, key, false).write(&store, row);
            }
        }
        out.len_of(&files);
        for f in &files {
            out.str(&f.path);
        }
        out.blob(&ans[..payload_end]);
    }
    whole(r)?;
    crate::publish_last(store);
    Ok(out.bytes)
}

fn skip_tool_payload(what: u8, r: &mut Reader<'_>) -> Result<usize, String> {
    if what == b'e' {
        for _ in 0..r.count() {
            let _ = r.u32();
            for _ in 0..r.count() {
                let _ = r.u32();
            }
            let _ = r.u8();
            let _ = r.str();
            let _ = r.u8();
        }
    } else {
        for _ in 0..r.count() {
            let _ = r.u32();
            let _ = r.u8();
            let _ = r.u8();
            let _ = r.u8();
        }
    }
    if !r.ok() {
        return Err("the tool answer does not read".to_owned());
    }
    Ok(r.pos())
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

#[cfg(all(test, unix))]
mod batch_tests {
    use std::path::Path;

    use hd_base::StableHasher;
    use hd_testkit::Scratch;

    use super::*;

    fn scratch(name: &str) -> Scratch {
        Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        )
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    fn fallback_id(ident: &str) -> Hash128 {
        let mut h = StableHasher::new("unnamed-source-set");
        h.str(ident);
        h.finish()
    }

    fn encode_check_cmd(
        tc: Hash128,
        std_hash: Hash128,
        name: &str,
        sources: &DiskSources,
        dep: Option<(&str, &str, &DiskSources)>,
        tests: bool,
        lints: bool,
    ) -> Vec<u8> {
        let mut w = Writer::default();
        // CMD_CHECK_ROLE = 0
        w.u8(0);
        w.hash(tc);
        w.hash(std_hash);
        w.str(name);
        // REQ_GOAL_CHECK_TESTS = 5, REQ_GOAL_ANALYZE = 4
        w.u8(if tests { 5 } else { 4 });
        let mut flags: u32 = (1 << 22) | (1 << 30); // F_HAS_GRANTS | F_APPEND_STD
        if lints {
            flags |= 1 << 5; // F_LINTS
        }
        w.u32(flags);
        w.u32(1);
        for _ in 0..3 {
            w.u8(0);
        }
        let n_pkgs = if dep.is_some() { 2 } else { 1 };
        w.u32(n_pkgs);
        let mut put_set = |pkg_name: &str, ident: &str, s: &DiskSources, partial: bool| {
            w.str(&hd_project::package_ident(pkg_name));
            if let Some(id) = s.identity() {
                w.u8(1);
                w.hash(id);
            } else {
                w.u8(0);
            }
            w.hash(fallback_id(ident));
            w.u8(0);
            w.u8(u8::from(partial));
        };
        put_set(name, name, sources, sources.partial());
        if let Some((dn, di, ds)) = dep {
            put_set(dn, di, ds, true);
        }
        let mut pw = Writer::default();
        let mut hw = Writer::default();
        let mut put_pkg = |pkg_name: &str,
                           ident: &str,
                           lib: bool,
                           reqs: &[(&str, u32)],
                           s: &DiskSources,
                           partial: bool,
                           manifest: &str| {
            let entries = s.list();
            pw.str(pkg_name);
            pw.str(ident);
            pw.u8(u8::from(lib));
            pw.len_of(reqs);
            for (k, at) in reqs {
                pw.str(k);
                pw.u32(*at);
            }
            pw.u32(0);
            pw.u32(0);
            pw.len_of(&entries);
            for e in &entries {
                pw.str(&e.path);
            }
            for e in &entries {
                pw.hash(e.stamp);
            }
            pw.u8(u8::from(s.identity().is_some()));
            pw.u8(u8::from(partial));
            hw.u8(1);
            hw.str(ident);
            hw.u8(0);
            hw.str(manifest);
            hw.u32(1);
            hw.u32(0);
        };
        if let Some((dn, di, ds)) = dep {
            put_pkg(
                name,
                name,
                false,
                &[(dn, 1)],
                sources,
                sources.partial(),
                "hd.toml",
            );
            put_pkg(dn, di, true, &[], ds, true, "../apple/hd.toml");
        } else {
            put_pkg(
                name,
                name,
                false,
                &[],
                sources,
                sources.partial(),
                "hd.toml",
            );
        }
        w.blob(&pw.bytes);
        w.blob(&hw.bytes);
        w.u8(0); // no check_roots
        w.u8(0); // no test_chunks
        // grants: [[], []]
        w.u32(0);
        w.u32(0);
        w.str("src");
        w.u8(u8::from(lints)); // want_texts
        w.u8(0); // want_links
        w.u8(0); // test_file = None
        w.bytes
    }

    /// Scheduling leaves the same cache entries and results, at every number of
    /// jobs.
    #[test]
    fn workspace_checks_give_the_same_results_and_cache_bytes() {
        let dir = scratch("check-workspace-order");
        let members = ["seed", "zebra", "apple", "middle", "last"];
        let files = ["src/f0/mod.hd".to_owned(), "src/lib.hd".to_owned()];
        for name in members {
            let root = dir.join(name);
            write(&root, "src/lib.hd", "pub fn answer() -> i32: +42\n");
            write(&root, "src/f0/mod.hd", "pub fn zero() -> i32: 0\n");
        }
        let std = stdlib::library().expect("std");
        let tc = hd_driver::toolchains_for(WasmTarget::Wasm32, std.hash).program;
        let load =
            |name: &str| DiskSources::of(&dir.join(name).to_string_lossy(), "src", &files, None);
        let apple_dep = || {
            let mut s = load("apple");
            s.retain(|p| hd_project::role_of(p) == hd_project::Role::Lib);
            s
        };
        let check = |names: &[&str], store: &hd_cache::MemoryStore, threads: usize| {
            let build_works = |lints: bool| -> Vec<BatchWork> {
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let lib_src = load(name);
                        let mut test_src = load(name);
                        test_src.add_synthetic("tests/$doc0.hd", "use pkg.f0.{nothing}\n");
                        let dep_s = (*name == "last").then(apple_dep);
                        let role = |src: DiskSources, is_test: bool| {
                            let dep_ref = dep_s.as_ref().map(|d| ("apple", "../apple", d));
                            let cmd_job =
                                encode_check_cmd(tc, std.hash, name, &src, dep_ref, is_test, lints);
                            let mut sets = vec![ResolvedSet::DiskOwned(src.clone())];
                            if let Some(d) = &dep_s {
                                sets.push(ResolvedSet::DiskOwned(d.clone()));
                            }
                            sets.push(ResolvedSet::Std(std));
                            sets.push(ResolvedSet::DiskOwned(src));
                            if let Some(d) = &dep_s {
                                sets.push(ResolvedSet::DiskOwned(d.clone()));
                            }
                            BatchRole {
                                signal_ready: is_test,
                                toolchain: tc,
                                sets,
                                cmd_job,
                            }
                        };
                        BatchWork {
                            after: Vec::from_iter((i == 4).then_some(After::Ready(1))),
                            roles: vec![role(lib_src, false), role(test_src, true)],
                        }
                    })
                    .collect()
            };
            let mut found = run_batch(&build_works(false), threads, store).expect("check");
            found.extend(run_batch(&build_works(true), threads, store).expect("lint"));
            found
        };
        check(&["seed"], &hd_cache::MemoryStore::default(), 1);
        let run = |jobs| {
            let store = hd_cache::MemoryStore::default();
            let found = check(&members, &store, jobs);
            let entries = store
                .drain_new()
                .into_iter()
                .map(|(kind, key)| ((kind, key), store.get(kind, &key).expect("payload")))
                .collect::<hd_base::HashMap<_, _>>();
            assert!(!entries.is_empty());
            (found, entries)
        };
        let (reference, entries) = run(1);
        for jobs in [2, 8] {
            let (found, actual) = run(jobs);
            assert!(found == reference, "other results with {jobs} workers");
            assert_eq!(actual.len(), entries.len());
            for (key, bytes) in &entries {
                assert!(
                    actual.get(key) == Some(bytes),
                    "different cache payload at {key:?} with {jobs} workers"
                );
            }
        }
    }
}

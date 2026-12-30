//! Binary host request dispatcher (`FrontKeep::serve`), protocol opcodes
//! (`mod op`), front-half entry point (`run`), and `lex`-stage tool queries
//! (`Tool`) for the front stage (#3384).
//!
//! Every constant in [`op`] mirrors `selfhost/src/front/protocol.hd` verbatim
//! and is verified by `tests/unit/front.rs` so both sides cannot drift. Any
//! unknown opcode or sub-opcode records a stage bug and aborts the run instead
//! of silently answering with an empty reply.
//!
//! Cost: O(1) dispatch per request, zero copies of unchanged cache or record
//! payloads across Wasm.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::diag::DiagBuf;
use hd_base::syntax::columns::File;
use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_base::{BuildProfile, Hash128, NotImplemented, Stage};
use hd_cache::{CacheStore, EntryKind};
use hd_project::{PackageIn, Scope, SourceEntry, SourceSet};

#[cfg(feature = "threads")]
use super::pool::Mail;
use super::pool::{
    Blobs, Board, BuildingIndex, CheckSlots, IfaceBlobs, IfaceEntry, IndexJob, ParseCache, Parsed,
    Parsing, SharedBoard, kind_of, run_with_pool, wlock, write_sections,
};
use super::wire::{
    decode_front_done, encode_start, listing, r_u16, r_u32s, skim_key, w_u32s, write_packages,
};
use super::{FrontOut, NOWHERE};
use crate::session::Session;
use crate::values::CachePlace;
use crate::{
    CacheSection, Counters, Goal, Host, Owed, Packages, SourceFlags, TestProgram, Texts, lock,
    par_files, selfhost, u32_of,
};

macro_rules! protocol_ops {
    (
        u8 { $( $(#[$m8:meta])* $n8:ident = $v8:expr, )* }
        u32 { $( $(#[$m32:meta])* $n32:ident = $v32:expr, )* }
        project_u32 { $( $pu32:ident = $pvu32:expr, )* }
        project_u8 { $( $pu8:ident = $pvu8:expr, )* }
        goal_u8 { $( $gu8:ident = $gvu8:expr, )* }
    ) => {
        /// Shared binary host protocol constants mirrored verbatim in
        /// `selfhost/src/front/protocol.hd`, `selfhost/src/graph/project.hd`,
        /// and `selfhost/src/graph/about.hd`.
        pub mod op {
            $( $(#[$m8])* pub const $n8: u8 = $v8; )*
            $( $(#[$m32])* pub const $n32: u32 = $v32; )*

            /// `Project.flags` and `ASKS_*` wire values mirrored in
            /// `selfhost/src/graph/project.hd`.
            pub mod project {
                $( pub const $pu32: u32 = $pvu32; )*
                $( pub const $pu8: u8 = $pvu8; )*

                #[cfg(feature = "testing")]
                pub const ALL_U32: &[(&str, u32)] = &[
                    $( (stringify!($pu32), $pu32), )*
                ];
                #[cfg(feature = "testing")]
                pub const ALL_U8: &[(&str, u8)] = &[
                    $( (stringify!($pu8), $pu8), )*
                ];
            }

            /// `Goal` wire tags mirrored in `selfhost/src/graph/about.hd`.
            pub mod goal {
                $( pub const $gu8: u8 = $gvu8; )*

                #[cfg(feature = "testing")]
                pub const ALL_U8: &[(&str, u8)] = &[
                    $( (stringify!($gu8), $gu8), )*
                ];
            }

            /// Complete list of shared `u8` protocol constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U8: &[(&str, u8)] = &[
                $( (stringify!($n8), $n8), )*
            ];

            /// Complete list of shared `u32` protocol constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U32: &[(&str, u32)] = &[
                $( (stringify!($n32), $n32), )*
            ];
        }
    };
}

protocol_ops! {
    u8 {
        // Request opcodes (1..=29).
        OP_INIT_SOURCES = 1,
        OP_SKIM_READ = 2,
        OP_SKIM_WRITE = 3,
        OP_PAR_SKIMS = 4,
        OP_BLOB_READ = 5,
        OP_BLOB_PACK = 6,
        OP_PUT_SECTIONS = 7,
        OP_CACHE_GET = 8,
        OP_CACHE_PUT = 9,
        OP_SPLIT_ROW = 10,
        OP_RECORD_OPEN = 11,
        OP_RECORD_WRITE = 12,
        OP_FILE_TEXT = 13,
        OP_SOURCE = 14,
        OP_PARSED = 15,
        OP_INDEX_GET = 16,
        OP_INDEX_PUT = 17,
        OP_HOST_FS = 18,
        OP_SESSION = 19,
        OP_STOP_CHECK = 20,
        OP_WORK_ADD = 21,
        OP_PUBLISH_PROJECT = 22,
        OP_PUBLISH_BATCH = 23,
        OP_PUBLISH_CHECK = 24,
        OP_SET_ERRORS = 25,
        OP_START_JOB = 26,
        OP_WAIT_JOBS = 27,
        OP_WORKER_GET = 28,
        OP_END_JOB = 29,

        // Entry kinds (`hd_cache::EntryKind`).
        KIND_PARSE = 0,
        KIND_CHECK = 1,
        KIND_LINT = 2,
        KIND_USES = 3,
        KIND_GRAPH = 4,

        // `hd_base::work::Counter` tags for `OP_WORK_ADD`.
        WORK_DISCOVERED_FILES = 0,
        WORK_STAGE_JOBS = 1,
        WORK_STAGE_PARSES = 2,
        WORK_STAGE_IFACES = 3,
        WORK_STAGE_INTERFACES = 4,
        WORK_STAGE_BODIES = 5,

        // Sub-tags inside `OP_PUBLISH_BATCH`.
        PB_IFACE = 0,
        PB_CHECK = 1,
        PB_SETTLE = 2,
        PB_FOUND = 3,

        // Sub-opcodes for `OP_HOST_FS`.
        FS_MANIFEST = 0,
        FS_SOURCES = 1,
        FS_LEFT = 2,

        // Sub-opcodes for `OP_SESSION`.
        SESS_BINDS = 0,
        SESS_HELD = 1,
        SESS_BEFORE = 2,
        SESS_IMPLEMENTS = 3,
        SESS_NEEDS = 4,
        SESS_KEPT_INPUT = 5,
        SESS_LINES = 6,

        // Sub-opcodes for `OP_WORKER_GET`.
        W_PROJECT = 0,
        W_INTERFACE = 1,
        W_ANCHORS = 2,
        W_DEEP = 3,
        W_LOOSE = 4,
        W_SETTLED = 5,
        W_CHECK_PART = 6,
        W_HAS_ERRORS = 7,

        // `OP_WORKER_GET(W_CHECK_PART)` slot numbers.
        PART_FLOW = 0,
        PART_JOINT = 1,
        PART_BINDINGS = 2,

        // `OP_PAR_SKIMS` response mode and entry tags.
        SKIM_MODE_PARALLEL = 1,
        SKIM_MODE_SERIAL = 2,
        SKIM_NONE = 0,
        SKIM_BYTES = 1,
        SKIM_TEXT = 2,

        // `OP_RECORD_WRITE` piece tags.
        REC_STORED = 0,
        REC_MADE = 1,

        // `Found` entry kinds sent by Rust's post-front `report` queries.
        FOUND_DECLARATION = 6,
        FOUND_NODE = 7,

        // Task scheduling order tags passed in `encode_start`.
        ORDER_ASKED = 0,
        ORDER_RANK = 1,
        ORDER_SEEDED = 2,
    }
    u32 {
        // Run configuration bits passed in `encode_start`.
        RUN_METADATA_ONLY = 1,
        RUN_WANTS_POSITIONS = 2,
        RUN_DOC_SCOPES = 4,
        RUN_C_TABLES = 8,
        RUN_HAS_SESSION = 16,
        RUN_HAS_GRANTS = 32,
        RUN_HAS_QUERY = 64,
        RUN_PROGRAM_GOAL = 128,
        RUN_TESTS_GOAL = 256,
        RUN_HAS_HOSTS = 512,
        RUN_RENDER_TIR = 1024,
        RUN_IS_REPL = 2048,

        // Whole-blob read sentinel (`u32::MAX`).
        READ_ALL = u32::MAX,
    }
    project_u32 {
        INTERFACES = 2,
        VERIFY = 4,
        LINTS = 512,
        WASM64 = 1024,
        RELEASE = 2048,
    }
    project_u8 {
        ASKS_NOTHING = 0,
        ASKS_COMPLETION = 1,
        ASKS_NAMES = 2,
        ASKS_USES = 3,
        ASKS_ANNOTATE = 4,
    }
    goal_u8 {
        GOAL_PROGRAM = 0,
        GOAL_ENGINE = 1,
        GOAL_FIXTURE = 2,
        GOAL_TESTS = 3,
        GOAL_CHECK_TESTS = 4,
        GOAL_CHECK = 5,
        GOAL_INPUT = 6,
    }
}

fn entry_kind(tag: u8) -> Option<EntryKind> {
    match tag {
        op::KIND_PARSE => Some(EntryKind::Parse),
        op::KIND_CHECK => Some(EntryKind::Check),
        op::KIND_LINT => Some(EntryKind::Lint),
        op::KIND_USES => Some(EntryKind::Uses),
        op::KIND_GRAPH => Some(EntryKind::Graph),
        _ => None,
    }
}

fn work_counter(tag: u8) -> Option<Counter> {
    match tag {
        op::WORK_DISCOVERED_FILES => Some(Counter::DiscoveredFiles),
        op::WORK_STAGE_JOBS => Some(Counter::StageJobs),
        op::WORK_STAGE_PARSES => Some(Counter::StageParses),
        op::WORK_STAGE_IFACES => Some(Counter::StageIfaces),
        op::WORK_STAGE_INTERFACES => Some(Counter::StageInterfaces),
        op::WORK_STAGE_BODIES => Some(Counter::StageBodies),
        _ => None,
    }
}

/// Per-job RAII guards so claims are released on trap or failure.
#[derive(Default)]
pub(super) struct JobCtx<'a> {
    pub(super) name: String,
    _span: Option<hd_base::trace::Span>,
    pub(super) started: u64,
    parsing: Option<Parsing<'a>>,
    index: Option<BuildingIndex<'a>>,
    pub(super) failed: Option<NotImplemented>,
    owed: Vec<Owed<'a>>,
}

impl JobCtx<'_> {
    pub(super) fn named(name: String, started: u64) -> Self {
        Self {
            _span: Some(hd_base::trace::span("task", || name.clone())),
            started,
            name,
            ..Self::default()
        }
    }
}

/// Coordinator-only context passed into the unified `FrontKeep::serve` dispatcher.
pub(super) struct CoordCtx<'a, 's, 'c> {
    pub(super) board: &'c Board,
    pub(super) sets: &'c [&'a dyn SourceSet],
    pub(super) listed: &'c [Vec<SourceEntry>],
    pub(super) own: &'c RefCell<Option<JobCtx<'s>>>,
    pub(super) parallel: bool,
}

/// Lifetime-free front resources kept on `Run` for lazy post-front calls
/// (`template_plans`, `declaration`, `node`). Keeping this `'static` preserves
/// `Run<'a>` covariance over `'a`.
pub(crate) struct FrontKeep {
    pub(super) stages: selfhost::Session,
    pub(super) blobs: Blobs,
    pub(super) shared: SharedBoard,
    parses: OnceLock<ParseCache>,
    index_entry: OnceLock<Option<CacheSection>>,
    index_job: IndexJob,
}

fn index_key(std_hash: Hash128) -> Hash128 {
    let mut k = hd_base::StableHasher::new("import-index");
    k.hash(std_hash);
    k.finish()
}

pub(super) struct FrontState<'a> {
    pub(super) host: &'a Host<'a>,
    pub(super) toolchain: Hash128,
    pub(super) declaration_sources: Vec<&'a dyn SourceSet>,
    pub(super) session: Option<&'a Session>,
    pub(super) failed_inputs: Vec<u32>,
    pub(super) keep: Arc<FrontKeep>,
    pub(super) texts: OnceLock<Texts<'a>>,
    pub(super) stage_stop: Mutex<Option<(Stage, NotImplemented)>>,
    pub(super) aborted: AtomicBool,
    pub(super) counters: Mutex<Box<Counters>>,
}

impl FrontState<'_> {
    /// True when an external source error (corrupt std or concurrent file edit)
    /// must stop the run and prevent writing cache entries.
    pub(super) fn stop_err(&self) -> bool {
        self.host.std.has_read_errors() || self.texts.get().is_some_and(|t| t.changed().is_some())
    }

    /// True when the run should stop due to either an external source error or
    /// a recorded stage bug (such as an unknown host request).
    pub(super) fn should_stop(&self) -> bool {
        self.stop_err() || self.aborted.load(Ordering::Acquire)
    }

    pub(super) fn count_task(&self, kind: &'static str, started: u64) {
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += self.host.clock.now_ns().saturating_sub(started);
    }
}

impl FrontKeep {
    #[cfg(feature = "testing")]
    pub(super) fn empty_for_test(
        stages: selfhost::Session,
        blobs: Blobs,
        shared: SharedBoard,
        index_job: IndexJob,
    ) -> Self {
        Self {
            stages,
            blobs,
            shared,
            parses: OnceLock::new(),
            index_entry: OnceLock::new(),
            index_job,
        }
    }

    pub(crate) fn end_stages(&self) {
        self.stages.end();
    }

    pub(crate) fn ended_by(&self, e: &NotImplemented) -> Option<bool> {
        self.stages.ended_by(e)
    }

    fn held_index<'a>(&'a self, host: &'a Host<'_>, toolchain: Hash128) -> Option<&'a [u8]> {
        host.std.held_import_index().or_else(|| {
            self.index_entry
                .get_or_init(|| {
                    let key = index_key(host.std.hash);
                    let Some(b) = host.store.get(EntryKind::Graph, &key) else {
                        host.store.abandon(EntryKind::Graph, &key);
                        return None;
                    };
                    crate::cache_sections(&b, key, toolchain)?
                        .into_iter()
                        .next()
                })
                .as_deref()
        })
    }

    /// Single unified binary host dispatcher for coordinator, workers, and lazy
    /// post-front calls. Any unknown opcode or sub-opcode stops the run as a
    /// bug of the front stage instead of answering with an empty reply.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn serve<'a, 's>(
        &'s self,
        host: &'s Host<'a>,
        toolchain: Hash128,
        texts: Option<&Texts<'a>>,
        state: Option<&'s FrontState<'a>>,
        coord: Option<&CoordCtx<'a, 's, '_>>,
        job: &mut JobCtx<'s>,
        req: &[u8],
        want_cols: bool,
    ) -> Vec<u8> {
        match self.serve_inner(host, toolchain, texts, state, coord, job, req, want_cols) {
            Ok(bytes) => bytes,
            Err(what) => {
                let bug =
                    NotImplemented::bug(Stage::UnitGraph, format!("the front stage sent {what}"));
                job.failed.get_or_insert_with(|| bug.clone());
                if let Some(st) = state {
                    lock(&st.stage_stop).get_or_insert((bug.stage, bug));
                    st.aborted.store(true, Ordering::Release);
                }
                if let Some(co) = coord {
                    co.board.abort();
                }
                Vec::new()
            }
        }
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn serve_inner<'a, 's>(
        &'s self,
        host: &'s Host<'a>,
        toolchain: Hash128,
        texts: Option<&Texts<'a>>,
        state: Option<&'s FrontState<'a>>,
        coord: Option<&CoordCtx<'a, 's, '_>>,
        job: &mut JobCtx<'s>,
        req: &[u8],
        want_cols: bool,
    ) -> Result<Vec<u8>, String> {
        if req.is_empty() {
            return Err("an empty host request".to_owned());
        }
        let should_stop = state.map_or_else(|| host.std.has_read_errors(), FrontState::should_stop);
        let mut r = Reader::new(req);
        let opcode = r.u8();
        let need_coord = || format!("coordinator-only request opcode {opcode} outside coordinator");
        let need_state = || format!("run-only request opcode {opcode} outside run");
        match opcode {
            op::OP_INIT_SOURCES => {
                let (st, co) = (state.ok_or_else(need_state)?, coord.ok_or_else(need_coord)?);
                let sources: Vec<(u16, String)> = (0..r.count())
                    .filter_map(|_| {
                        let (p, at) = (r.u32() as usize, r.u32() as usize);
                        Some((
                            u16::try_from(p).ok()?,
                            co.listed.get(p)?.get(at)?.path.clone(),
                        ))
                    })
                    .collect();
                let n = sources.len();
                let _ = st.texts.set(Texts::lazy(&sources, co.sets));
                let _ = self.parses.set(ParseCache::new(n));
            }
            op::OP_SKIM_READ => {
                let co = coord.ok_or_else(need_coord)?;
                return Ok(co
                    .sets
                    .get(r.u32() as usize)
                    .and_then(|s| skim_key(toolchain, *s))
                    .and_then(|k| CachePlace::new(toolchain, k, false).read(host.store))
                    .unwrap_or_default());
            }
            op::OP_SKIM_WRITE => {
                let co = coord.ok_or_else(need_coord)?;
                let (p, bytes) = (r.u32() as usize, r.blob());
                if !should_stop
                    && let Some(k) = co.sets.get(p).and_then(|s| skim_key(toolchain, *s))
                {
                    CachePlace::new(toolchain, k, false).write(host.store, bytes);
                }
            }
            op::OP_PAR_SKIMS => {
                let co = coord.ok_or_else(need_coord)?;
                let Some((texts, parses)) = texts.zip(self.parses.get()) else {
                    return Ok(vec![0]);
                };
                let wanted: Vec<usize> = r_u32s(&mut r).into_iter().map(|m| m as usize).collect();
                if co.parallel {
                    let skims = par_files(host.executor, &wanted, |m| {
                        let (pkg, path) = texts.source_of(m)?;
                        if let Some(k) = co.sets[usize::from(pkg)].precomputed_skim(path) {
                            return Some(k.to_vec());
                        }
                        Some(
                            parses
                                .file(&self.stages, m, &texts[m], path)
                                .ok()?
                                .skim()
                                .to_vec(),
                        )
                    });
                    let parts: Vec<(u8, &[u8])> = skims
                        .iter()
                        .map(|skim| match skim {
                            Some(b) => (op::SKIM_BYTES, b.as_slice()),
                            None => (op::SKIM_NONE, &[][..]),
                        })
                        .collect();
                    return Ok(skims_answer(op::SKIM_MODE_PARALLEL, &parts));
                }
                let parts: Vec<(u8, &[u8])> = wanted
                    .into_iter()
                    .map(|m| {
                        let Some((pkg, path)) = texts.source_of(m) else {
                            return (op::SKIM_NONE, &[][..]);
                        };
                        if let Some(k) = co.sets[usize::from(pkg)].precomputed_skim(path) {
                            return (op::SKIM_BYTES, k);
                        }
                        add(Counter::StageParses, 1);
                        add(Counter::LexedBytes, u64::from(u32_of(texts[m].len())));
                        (op::SKIM_TEXT, texts[m].as_bytes())
                    })
                    .collect();
                return Ok(skims_answer(op::SKIM_MODE_SERIAL, &parts));
            }
            op::OP_BLOB_READ => {
                let (id, off, len) = (r.u32(), r.u32() as usize, r.u32());
                let s = self.blobs.get(id);
                let sl = if len == op::READ_ALL {
                    s.get(off..)
                } else {
                    s.get(off..off.saturating_add(len as usize))
                };
                return Ok(sl.unwrap_or_default().to_vec());
            }
            op::OP_BLOB_PACK => {
                let (id, len) = self.blobs.pack(&r_u32s(&mut r));
                let mut w = Writer::default();
                w.u32(id);
                w.u32(len);
                return Ok(w.bytes);
            }
            op::OP_PUT_SECTIONS => {
                let pack_row = r.u8() != 0;
                let ids: Vec<u32> = (0..r.count())
                    .map(|_| self.blobs.push_bytes(r.blob()))
                    .collect();
                let (rb, rl) = if pack_row {
                    self.blobs.pack(&ids)
                } else {
                    (0, 0)
                };
                let mut w = Writer::default();
                w.u32(rb);
                w.u32(rl);
                w_u32s(&mut w, &ids);
                return Ok(w.bytes);
            }
            op::OP_CACHE_GET => {
                let st = state.ok_or_else(need_state)?;
                let kind_tag = r.u8();
                let kind = entry_kind(kind_tag)
                    .ok_or_else(|| format!("an unknown cache entry kind {kind_tag}"))?;
                let (key, owe, mask) = (r.hash(), r.u8() != 0, r_u16(&mut r));
                let secs = host
                    .store
                    .get(kind, &key)
                    .and_then(|b| crate::cache_sections(&b, key, toolchain));
                add(Counter::EntryLookups, 1);
                let mut c = lock(&st.counters);
                *if secs.is_some() {
                    c.hits.entry(kind.as_str())
                } else {
                    c.misses.entry(kind.as_str())
                }
                .or_default() += 1;
                drop(c);
                let Some(secs) = secs else {
                    if owe {
                        job.owed.push(Owed {
                            store: host.store,
                            kind,
                            key,
                        });
                    }
                    return Ok(vec![0]);
                };
                let mut w = Writer::default();
                w.u8(1);
                write_sections(&mut w, &self.blobs, secs, mask);
                return Ok(w.bytes);
            }
            op::OP_CACHE_PUT => {
                let kind_tag = r.u8();
                let kind = entry_kind(kind_tag)
                    .ok_or_else(|| format!("an unknown cache entry kind {kind_tag}"))?;
                let (key, n) = (r.hash(), r.count());
                let (mut refs, mut ids) = (Vec::with_capacity(n), Vec::with_capacity(n));
                for i in 0u16..u16::try_from(n).unwrap_or(u16::MAX) {
                    let b = r.blob();
                    refs.push((i, 0u32, b));
                    ids.push(self.blobs.push_bytes(b));
                }
                if should_stop {
                    host.store.abandon(kind, &key);
                } else {
                    host.store.put(
                        kind,
                        &key,
                        &hd_cache::encode_entry(kind, crate::LAYOUT, key, toolchain, 0, &refs),
                    );
                }
                let mut w = Writer::default();
                w_u32s(&mut w, &ids);
                return Ok(w.bytes);
            }
            op::OP_SPLIT_ROW => {
                let (rec, off, len, mask) =
                    (r.u32(), r.u32() as usize, r.u32() as usize, r_u16(&mut r));
                let Some(secs) = self.blobs.split_row(rec, off, len) else {
                    return Ok(vec![0]);
                };
                let mut w = Writer::default();
                w.u8(1);
                write_sections(&mut w, &self.blobs, secs, mask);
                return Ok(w.bytes);
            }
            op::OP_RECORD_OPEN => {
                let Some(bytes) = CachePlace::new(toolchain, r.hash(), false).held(host.store)
                else {
                    return Ok(vec![0]);
                };
                let mut rr = Reader::new(&bytes);
                let (index, start) = (rr.blob().to_vec(), rr.pos());
                if !rr.ok() {
                    return Ok(vec![0]);
                }
                let mut w = Writer::default();
                w.u8(1);
                w.u32(self.blobs.push(bytes));
                w.u32(u32_of(start));
                w.blob(&index);
                return Ok(w.bytes);
            }
            op::OP_RECORD_WRITE => {
                let (key, old_blob, old_start, mut changed, index) =
                    (r.hash(), r.u32(), r.u32() as usize, r.u8() != 0, r.blob());
                let old_sec = (old_blob != 0).then(|| self.blobs.get(old_blob));
                let mut pieces = Vec::new();
                for _ in 0..r.count() {
                    match r.u8() {
                        op::REC_STORED => {
                            let (from, len) = (r.u32() as usize, r.u32() as usize);
                            if let Some(o) = &old_sec {
                                let s = o.range.start + old_start + from;
                                pieces.push(CacheSection {
                                    bytes: Arc::clone(&o.bytes),
                                    range: s..s + len,
                                });
                            }
                        }
                        op::REC_MADE => {
                            let made = self.blobs.get(r.u32());
                            if r.u8() != 0 {
                                let (from, len) = (r.u32() as usize, r.u32() as usize);
                                changed |= old_sec
                                    .as_ref()
                                    .and_then(|o| o.get(old_start + from..old_start + from + len))
                                    != Some(&*made);
                            }
                            pieces.push(made);
                        }
                        other => {
                            return Err(format!("an unknown OP_RECORD_WRITE piece tag {other}"));
                        }
                    }
                }
                if changed && !should_stop {
                    let mut w = Writer {
                        bytes: Vec::with_capacity(
                            4 + index.len() + pieces.iter().map(|p| p.len()).sum::<usize>(),
                        ),
                    };
                    w.blob(index);
                    for p in &pieces {
                        w.bytes.extend_from_slice(p);
                    }
                    CachePlace::new(toolchain, key, false).write(host.store, &w.bytes);
                }
            }
            op::OP_FILE_TEXT => {
                let m = r.u32() as usize;
                return Ok(texts
                    .and_then(|t| (m < t.len()).then(|| t[m].as_bytes().to_vec()))
                    .unwrap_or_default());
            }
            op::OP_SOURCE => {
                let m = r.u32() as usize;
                let Some((t, p)) = texts.zip(self.parses.get()) else {
                    return Ok(Vec::new());
                };
                let (parsing, ans) = p.source(m, &t[m], want_cols);
                if parsing.is_some() {
                    job.parsing = parsing;
                } else if ans.last() == Some(&0) {
                    add(Counter::LexedBytes, u64::from(u32_of(t[m].len())));
                }
                return Ok(ans);
            }
            op::OP_PARSED => {
                let _m = r.u32();
                if let Some(p) = job.parsing.take() {
                    let res = File::of(p.len, r.blob().to_vec())
                        .map(Arc::new)
                        .map_err(|e| {
                            NotImplemented::bug(Stage::Parse, format!("a file does not read: {e}"))
                        });
                    let err = res.as_ref().err().cloned();
                    if err.is_none() {
                        p.keep(res);
                    }
                    job.failed = err.or(job.failed.take());
                }
            }
            op::OP_INDEX_GET => loop {
                if let Some(rows) = self.held_index(host, toolchain) {
                    return Ok(rows.to_vec());
                }
                let taken = std::mem::replace(&mut *lock(&self.index_job.building), true);
                if !taken {
                    job.index = Some(BuildingIndex(&self.index_job));
                    return Ok(Vec::new());
                }
                drop(
                    self.index_job
                        .ended
                        .wait_while(lock(&self.index_job.building), |b| *b),
                );
            },
            op::OP_INDEX_PUT => {
                let rows = r.blob();
                host.std.keep_import_index(rows.into());
                let key = index_key(host.std.hash);
                if should_stop {
                    host.store.abandon(EntryKind::Graph, &key);
                } else {
                    host.store.put(
                        EntryKind::Graph,
                        &key,
                        &hd_cache::encode_entry(
                            EntryKind::Graph,
                            crate::LAYOUT,
                            key,
                            toolchain,
                            0,
                            &[(0, 0, rows)],
                        ),
                    );
                }
                job.index = None;
            }
            op::OP_HOST_FS => {
                let st = state.ok_or_else(need_state)?;
                return match r.u8() {
                    op::FS_MANIFEST => {
                        Ok(host.sources.read("hd.toml").map_or_default(|b| b.to_vec()))
                    }
                    op::FS_SOURCES => {
                        let listed = st
                            .declaration_sources
                            .get(r.u32() as usize)
                            .map_or_default(|s| s.list());
                        let mut w = Writer::default();
                        w.len_of(&listed);
                        for e in &listed {
                            w.str(&e.path);
                        }
                        Ok(w.bytes)
                    }
                    op::FS_LEFT => {
                        let (p, path) = (r.u32() as usize, r.str());
                        Ok(st
                            .declaration_sources
                            .get(p)
                            .and_then(|s| s.read(path))
                            .map_or_default(|b| b.to_vec()))
                    }
                    other => Err(format!("an unknown OP_HOST_FS sub-opcode {other}")),
                };
            }
            op::OP_SESSION => {
                let session = state.and_then(|st| st.session);
                let failed_inputs = state.map_or(&[][..], |st| st.failed_inputs.as_slice());
                return Session::serve(session, failed_inputs, &self.blobs, &mut r)
                    .map_err(|sub| format!("an unknown OP_SESSION sub-opcode {sub}"));
            }
            op::OP_STOP_CHECK => return Ok(if should_stop { vec![1] } else { Vec::new() }),
            op::OP_WORK_ADD => {
                let tag = r.u8();
                let counter = work_counter(tag)
                    .ok_or_else(|| format!("an unknown work counter {tag} in OP_WORK_ADD"))?;
                add(counter, r.u64());
            }
            op::OP_PUBLISH_PROJECT => {
                let _ = self.shared.project.set(r.blob().to_vec());
            }
            op::OP_PUBLISH_BATCH => {
                while !r.at_end() {
                    match r.u8() {
                        op::PB_IFACE => {
                            let (u, loose, deep) = (r.u32() as usize, r.u8() != 0, r.hash());
                            let entry = IfaceEntry {
                                blobs: IfaceBlobs {
                                    blob: r.u32(),
                                    anchors: r.u32(),
                                    private: r.u32(),
                                    looped: r.u32(),
                                    broken: r.u32(),
                                    uses: r.u32(),
                                },
                                deep,
                                tail: r.blob().to_vec(),
                            };
                            let mut g = wlock(&self.shared.ifaces);
                            if g.len() <= u {
                                g.resize_with(u + 1, || None);
                            }
                            g[u] = Some(entry);
                            drop(g);
                            if loose {
                                lock(&self.shared.loose).push(u32_of(u));
                            }
                        }
                        op::PB_CHECK => {
                            let m = r.u32() as usize;
                            let slots = CheckSlots {
                                flow: r.u32(),
                                joint: r.u32(),
                                bindings: r.u32(),
                            };
                            let mut g = wlock(&self.shared.checks);
                            if g.len() <= m {
                                g.resize(m + 1, CheckSlots::default());
                            }
                            g[m] = slots;
                        }
                        op::PB_SETTLE => {
                            let u = r.u32();
                            if let Some(p) = self.parses.get() {
                                for m in r_u32s(&mut r) {
                                    let m = m as usize;
                                    if !p.found.get(m).is_some_and(|f| f.load(Ordering::Relaxed))
                                        && let Some(fp) = p.parses.get(m)
                                    {
                                        let mut s = lock(&fp.state);
                                        if matches!(*s, Parsed::Kept(Ok(_))) {
                                            *s = Parsed::Not;
                                        }
                                    }
                                }
                            }
                            lock(&self.shared.settled).push(u);
                        }
                        op::PB_FOUND => {
                            if let Some(p) = self.parses.get()
                                && let Some(f) = p.found.get(r.u32() as usize)
                            {
                                f.store(true, Ordering::Relaxed);
                            }
                        }
                        other => return Err(format!("an unknown OP_PUBLISH_BATCH tag {other}")),
                    }
                }
            }
            op::OP_PUBLISH_CHECK => {
                let m = r.u32() as usize;
                let slots = CheckSlots {
                    flow: r.u32(),
                    joint: r.u32(),
                    bindings: r.u32(),
                };
                let mut g = wlock(&self.shared.checks);
                if g.len() <= m {
                    g.resize(m + 1, CheckSlots::default());
                }
                g[m] = slots;
            }
            op::OP_SET_ERRORS => self.shared.has_errors.store(true, Ordering::Relaxed),
            op::OP_START_JOB => {
                let co = coord.ok_or_else(need_coord)?;
                let (w, k, name, payload) = (
                    r.u32() as usize,
                    r.u32(),
                    r.str().to_owned(),
                    r.blob().to_vec(),
                );
                if co.parallel {
                    #[cfg(feature = "threads")]
                    {
                        let mut boxes = lock(&co.board.boxes);
                        let Some(slot) = boxes.jobs.get_mut(w) else {
                            drop(boxes);
                            return Err(format!(
                                "an out-of-range worker index {w} in OP_START_JOB"
                            ));
                        };
                        *slot = Some(Mail {
                            key: k,
                            name,
                            payload,
                        });
                        drop(boxes);
                        co.board.mail[w].notify_one();
                    }
                    #[cfg(not(feature = "threads"))]
                    {
                        let _ = (w, k, payload);
                        return Err("parallel OP_START_JOB without `threads` feature".to_owned());
                    }
                } else {
                    let _ = (w, k, payload);
                    *co.own.borrow_mut() = Some(JobCtx::named(name, host.clock.now_ns()));
                }
            }
            op::OP_WAIT_JOBS => return Ok(coord.ok_or_else(need_coord)?.board.wait()),
            op::OP_WORKER_GET => {
                return self
                    .shared
                    .worker_get(&self.blobs, &mut r)
                    .map_err(|why| format!("an unknown OP_WORKER_GET {why}"));
            }
            op::OP_END_JOB => {
                let (st, co) = (state.ok_or_else(need_state)?, coord.ok_or_else(need_coord)?);
                let ok = co.own.borrow_mut().take().is_some_and(|mut j| {
                    if let Some(bug) = j.failed.take() {
                        lock(&st.stage_stop).get_or_insert((bug.stage, bug));
                        return false;
                    }
                    if st.should_stop() {
                        return false;
                    }
                    st.count_task(kind_of(&j.name).0, j.started);
                    true
                });
                return Ok(if ok { vec![1] } else { Vec::new() });
            }
            other => return Err(format!("an unknown host request opcode {other}")),
        }
        Ok(Vec::new())
    }

    pub(super) fn post_job<R>(
        &self,
        host: &Host<'_>,
        toolchain: Hash128,
        texts: &Texts<'_>,
        f: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let (mut inst, mut job) = (self.stages.hold()?, JobCtx::default());
        let ran = f(&mut inst, &mut |req| {
            self.serve(
                host,
                toolchain,
                Some(texts),
                None,
                None,
                &mut job,
                req,
                true,
            )
        });
        match job.failed.take() {
            Some(bug) => Err(bug),
            None => ran,
        }
    }
}

/// Runs the entire front half in one long-lived coordinator call, fanning out
/// worker jobs across `host.executor.threads()` threads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run<'a>(
    host: &'a Host<'a>,
    package: &str,
    packages: &Packages<'a>,
    goal: &Goal,
    metadata_only: bool,
    ins: &[PackageIn<'a>],
    sets: &[&'a dyn SourceSet],
    toolchain: Hash128,
    build_profile: BuildProfile,
    gates: &crate::opt::Gates,
) -> Result<FrontOut<'a>, DiagBuf> {
    let (threads, listed) = (host.executor.threads(), listing(ins));
    let keep = Arc::new(FrontKeep {
        stages: selfhost::Session::holding(threads),
        blobs: Blobs::default(),
        shared: SharedBoard::default(),
        parses: OnceLock::new(),
        index_entry: OnceLock::new(),
        index_job: IndexJob::default(),
    });
    let state = Arc::new(FrontState {
        host,
        toolchain,
        declaration_sources: packages.host_declaration_sources.clone(),
        session: packages.session,
        failed_inputs: packages.failed_inputs.to_vec(),
        keep,
        texts: OnceLock::new(),
        stage_stop: Mutex::default(),
        aborted: AtomicBool::new(false),
        counters: Mutex::default(),
    });
    let looping = (threads > 1).then(|| selfhost::Session::holding(1));
    let started = host.clock.now_ns();
    let answer = {
        let _tasks = hd_base::trace::span("phase", || "tasks".to_owned());
        run_with_pool(
            &state,
            looping.as_ref(),
            sets,
            &listed,
            |workers| {
                encode_start(
                    host,
                    package,
                    packages,
                    goal,
                    metadata_only,
                    ins,
                    sets,
                    &listed,
                    toolchain,
                    build_profile,
                    gates,
                    workers,
                )
            },
            threads,
        )
    };
    state.count_task("UnitGraph", started);
    if let Some(l) = &looping {
        l.end();
    }

    let mut diags = DiagBuf::default();
    if let Some((stage, stop)) = lock(&state.stage_stop).take() {
        crate::diagnostics::report_stop(&mut diags, stage, &stop);
    }
    let answer = match answer {
        Ok(b) => b,
        Err(stop) => {
            if !diags.has_errors() {
                crate::diagnostics::report_stop(&mut diags, stop.stage, &stop);
            }
            return Err(diags);
        }
    };
    if diags.has_errors() {
        return Err(diags);
    }
    let _records = hd_base::trace::span("phase", || "records".to_owned());
    let _package_result =
        (!metadata_only).then(|| hd_base::trace::span("task", || "PackageResult".to_owned()));
    let mut front = decode_front_done(
        &state,
        packages,
        ins,
        toolchain,
        build_profile,
        gates.key,
        &answer,
    )
    .ok_or_else(|| {
        let mut d = DiagBuf::default();
        let bug = NotImplemented::bug(
            Stage::UnitGraph,
            "the front coordinator's result does not read",
        );
        crate::diagnostics::report_stop(&mut d, Stage::UnitGraph, &bug);
        d
    })?;
    if !diags.is_empty() {
        diags.append(&front.out.diags);
        front.out.diags = diags;
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if state.stop_err() {
        if let Some(why) = front
            .texts
            .changed()
            .filter(|_| !host.std.has_read_errors())
        {
            front.out.diags.internal_error(NOWHERE, why);
        } else {
            crate::std_source_error(host.std, &mut front.out.diags);
        }
        if let Some(b) = &mut front.back {
            b.go_on = false;
        }
    }
    if front
        .back
        .as_ref()
        .is_some_and(|b| !b.go_on && b.tir_render.is_empty())
    {
        front.back = None;
    }
    Ok(front)
}

/// Thin wrapper for `lex`-stage tool queries (`source_flags`, `test_programs`).
pub(crate) struct Tool<'a> {
    pub package: &'a str,
    pub sources: &'a dyn SourceSet,
    pub store: &'a dyn CacheStore,
    pub toolchain: Hash128,
}

impl Tool<'_> {
    fn answer<T>(
        &self,
        what: u8,
        rest: &[u8],
        read: impl FnOnce(&mut Reader<'_>, &[SourceEntry]) -> Option<T>,
    ) -> Result<T, String> {
        let alone = [PackageIn {
            name: self.package,
            identity: self.package,
            sources: self.sources,
            scope: Scope::All,
            requires: Vec::new(),
            entries: Vec::new(),
            dev_requires: Vec::new(),
        }];
        let (files, key) = (listing(&alone), skim_key(self.toolchain, self.sources));
        let mut job = Writer::default();
        job.u8(what);
        write_packages(&mut job, &alone, &files);
        job.bytes.extend_from_slice(rest);
        let ans = hd_base::syntax::modules(&job.bytes, &mut |asked| {
            let asked = String::from_utf8_lossy(asked);
            match asked.split_once(' ').unwrap_or((&asked, "")) {
                ("skims", _) => key
                    .and_then(|k| CachePlace::new(self.toolchain, k, false).read(self.store))
                    .unwrap_or_default(),
                (_, of) => of
                    .parse()
                    .ok()
                    .and_then(|k: usize| self.sources.read(&files[0].get(k)?.path))
                    .map_or_default(|b| String::from_utf8_lossy(&b).into_owned().into_bytes()),
            }
        })?;
        let mut r = Reader::new(&ans);
        let found = read(&mut r, &files[0]);
        let rows: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        let found = found
            .filter(|_| r.ok() && r.at_end())
            .ok_or_else(|| "the package of a run does not read".to_owned())?;
        if let Some(key) = key {
            for rows in rows {
                CachePlace::new(self.toolchain, key, false).write(self.store, rows);
            }
        }
        Ok(found)
    }

    pub(crate) fn flags(&self) -> Result<Vec<SourceFlags>, String> {
        self.answer(b'f', &[], |r, files| {
            (0..r.count())
                .map(|_| {
                    Some(SourceFlags {
                        path: files.get(r.u32() as usize)?.path.clone(),
                        tests_block: r.u8() != 0,
                        fences: r.u8() != 0,
                        doc_includes: r.u8() != 0,
                    })
                })
                .collect()
        })
    }

    pub(crate) fn test_programs(&self, wanted: &Writer) -> Result<Vec<TestProgram>, String> {
        self.answer(b'e', &wanted.bytes, |r, files| {
            let name = |at: u32| Some(files.get(at as usize)?.path.clone());
            (0..r.count())
                .map(|_| {
                    let (own, keep, named, module) =
                        (r.u32(), r_u32s(r), r.u8() == 1, r.str().to_owned());
                    Some(TestProgram {
                        file: if own == u32::MAX {
                            None
                        } else {
                            Some(name(own)?)
                        },
                        keep: keep.into_iter().map(name).collect::<Option<_>>()?,
                        module: named.then_some(module),
                        here: r.u8() == 1,
                    })
                })
                .collect()
        })
    }
}

/// The answer to `OP_PAR_SKIMS`: `mode`, then each file's tag and, but for
/// `SKIM_NONE`, its bytes. It holds the text of every file that no record has
/// a skim of, so it is sized once: a buffer that doubles copies it as often as
/// it grows.
///
/// cost: one copy of the parts.
fn skims_answer(mode: u8, parts: &[(u8, &[u8])]) -> Vec<u8> {
    let held: usize = parts.iter().map(|(_, bytes)| 5 + bytes.len()).sum();
    let mut w = Writer {
        bytes: Vec::with_capacity(1 + held),
    };
    w.u8(mode);
    for (tag, bytes) in parts {
        w.u8(*tag);
        if *tag != op::SKIM_NONE {
            w.blob(bytes);
        }
    }
    w.bytes
}

/// Test-only probe exercising `selfhost::Session::ended_by` after a front
/// stage failure: triggers one failure, then performs `extra_calls` additional
/// `hold()` calls and returns how many times `ended_by` reported `Some(true)`
/// and `Some(false)`. `None` when the new session gives no instance, or the
/// failed one gives another.
#[cfg(feature = "testing")]
#[must_use]
pub fn probe_session_ended_by(extra_calls: usize) -> Option<(usize, usize)> {
    let session = selfhost::Session::holding(2);
    let first_err = {
        let mut held = session.hold().ok()?;
        // Send a job that traps in `front.wasm` (`parse bad` panics on parse usize).
        held.does(
            b"parse bad 00000000000000000000000000000000".to_vec(),
            &mut |_| Vec::new(),
            |why| NotImplemented::bug(Stage::Parse, format!("probe trap: {why}")),
        )
        .expect_err("expected front trap")
    };
    let mut told = usize::from(session.ended_by(&first_err) == Some(true));
    let mut silenced = 0;
    for _ in 0..extra_calls {
        let err = session.hold().err()?;
        match session.ended_by(&err) {
            Some(true) => told += 1,
            Some(false) => silenced += 1,
            None => {}
        }
    }
    Some((told, silenced))
}

/// Test-only probe that sends one raw request `req` to `FrontKeep::serve` and
/// returns `(recorded_bug_message, stop_check_triggered)` so unit tests can
/// verify every unknown opcode and sub-opcode stops the run.
#[cfg(feature = "testing")]
#[must_use]
pub fn probe_front_request(
    host: &Host<'_>,
    req: &[u8],
    with_coord: bool,
) -> (Option<String>, bool) {
    let keep = Arc::new(FrontKeep {
        stages: selfhost::Session::holding(1),
        blobs: Blobs::default(),
        shared: SharedBoard::default(),
        parses: OnceLock::new(),
        index_entry: OnceLock::new(),
        index_job: IndexJob::default(),
    });
    let state = FrontState {
        host,
        toolchain: Hash128(1),
        declaration_sources: Vec::new(),
        session: None,
        failed_inputs: Vec::new(),
        keep: Arc::clone(&keep),
        texts: OnceLock::new(),
        stage_stop: Mutex::default(),
        aborted: AtomicBool::new(false),
        counters: Mutex::default(),
    };
    let board = Board::new(1);
    let own = RefCell::new(None);
    let co = CoordCtx {
        board: &board,
        sets: &[],
        listed: &[],
        own: &own,
        parallel: true,
    };
    let mut job = JobCtx::default();
    let _ = keep.serve(
        host,
        Hash128(1),
        None,
        Some(&state),
        with_coord.then_some(&co),
        &mut job,
        req,
        false,
    );
    let stop_reply = keep.serve(
        host,
        Hash128(1),
        None,
        Some(&state),
        with_coord.then_some(&co),
        &mut job,
        &[op::OP_STOP_CHECK],
        false,
    );
    let bug = lock(&state.stage_stop)
        .as_ref()
        .map(|(_, stop)| stop.what.clone());
    (bug, !stop_reply.is_empty())
}

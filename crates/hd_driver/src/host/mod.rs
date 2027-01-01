//! Unified, domain-agnostic `DriverHost` boundary (#3384, Pieces 15–17).
//!
//! Provides opaque binary services to self-hosted compiler coordinators and
//! workers without referencing any compiler domain type, entry kind, task kind,
//! or work counter name:
//! - [`blobs`]: zero-copy [`BlobArena`] (`put`, `read`, `gather`, `split`, `free`)
//! - [`cache`]: [`hd_cache::CacheStore`] access indexed by `EntryKind::ALL`
//! - [`kv`]: namespace-keyed shared board, append logs, and atomic RAII claims
//! - [`sources`]: uniform `set_id`-indexed source sets and zero-copy `Texts`
//! - [`pool`]: `OP_PAR_MAP` fan-out and persistent affinity worker pool (`OP_POOL_*`)
//!
//! Every constant in [`op`] mirrors `selfhost/src/driver/protocol.hd` verbatim
//! and is verified by `tests/unit/front.rs` so both sides cannot drift.

pub(crate) mod blobs;
pub(crate) mod cache;
pub(crate) mod kv;
pub(crate) mod pool;
pub(crate) mod sources;

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_base::{NotImplemented, Stage};
use hd_project::{SourceEntry, SourceSet};

use blobs::BlobArena;
use cache::Owed;
use kv::{ClaimGuard, KvBoard};
use pool::{PoolBoard, PoolGuard};
use sources::SourceState;

use crate::toolchains::Toolchains;
use crate::{CacheSection, Counters, Host, lock, selfhost, u32_of};

/// Maximum synchronous cross-stage coordinator nesting depth (`OP_STAGE_CALL`
/// and `OP_PAR_MAP(PAR_COORD)`).
pub(crate) const MAX_STAGE_DEPTH: u8 = 3;
const MAX_RUN_DEPTH: usize = 8;

#[cfg(feature = "testing")]
mod call_spy {
    use std::cell::RefCell;

    thread_local! {
        static COUNTS: RefCell<Option<[usize; 256]>> = const { RefCell::new(None) };
    }

    pub(super) fn note(opcode: u8) {
        COUNTS.with(|c| {
            if let Some(arr) = c.borrow_mut().as_mut()
                && let Some(slot) = arr.get_mut(usize::from(opcode))
            {
                *slot += 1;
            }
        });
    }

    /// Runs `f` while counting `DriverHost` requests served on this thread by
    /// opcode (`0..256`), returning `(result, counts)`.
    pub fn with_host_call_counts<R>(f: impl FnOnce() -> R) -> (R, [usize; 256]) {
        struct Reset(Option<[usize; 256]>);
        impl Drop for Reset {
            fn drop(&mut self) {
                COUNTS.with(|c| *c.borrow_mut() = self.0.take());
            }
        }
        let prev = COUNTS.with(|c| c.borrow_mut().replace([0; 256]));
        let _reset = Reset(prev);
        let res = f();
        let counts = COUNTS.with(|c| c.borrow().unwrap_or([0; 256]));
        (res, counts)
    }
}

#[cfg(feature = "testing")]
pub use call_spy::with_host_call_counts;

pub(crate) fn rlock<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn wlock<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(PoisonError::into_inner)
}

macro_rules! host_protocol_ops {
    (
        u8 { $( $n8:ident = $v8:expr, )* }
        u32 { $( $n32:ident = $v32:expr, )* }
    ) => {
        /// Shared binary host protocol constants mirrored verbatim in
        /// `selfhost/src/driver/protocol.hd`.
        pub mod op {
            $( pub const $n8: u8 = $v8; )*
            $( pub const $n32: u32 = $v32; )*

            /// Complete list of shared `u8` host protocol constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U8: &[(&str, u8)] = &[$( (stringify!($n8), $n8), )*];

            /// Complete list of shared `u32` host protocol constants for drift tests.
            #[cfg(feature = "testing")]
            pub const ALL_U32: &[(&str, u32)] = &[$( (stringify!($n32), $n32), )*];
        }
    };
}

host_protocol_ops! {
    u8 {
        // Request opcodes (1..=31, disjoint from ASCII text commands `>= 0x20`).
        OP_BLOB_PUT = 1,
        OP_BLOB_READ = 2,
        OP_BLOB_GATHER = 3,
        OP_BLOB_SPLIT = 4,
        OP_BLOB_FREE = 5,
        OP_CACHE_GET = 6,
        OP_CACHE_PUT = 7,
        OP_CACHE_ABANDON = 8,
        OP_KV_GET = 9,
        OP_KV_PUT = 10,
        OP_KV_APPEND = 11,
        OP_KV_TAIL = 12,
        OP_CLAIM = 13,
        OP_CLAIM_FINISH = 14,
        OP_CLAIM_EVICT = 15,
        OP_SRC_BIND = 16,
        OP_SRC_LIST = 17,
        OP_SRC_READ = 18,
        OP_SRC_STATUS = 19,
        OP_PAR_MAP = 20,
        OP_POOL_START = 21,
        OP_POOL_SEND = 22,
        OP_POOL_WAIT = 23,
        OP_POOL_END = 24,
        OP_RUNTIME = 25,
        OP_BLOB_HASH = 27,
        OP_BLOB_SCAN = 28,
        OP_HKV_GET = 29,
        OP_HKV_PUT = 30,
        OP_KV_SLOT = 31,
        // Stage-slot lifecycle and synchronous cross-stage calls (`>= 0x80`,
        // disjoint from ASCII text commands `0x20..=0x7F`).
        OP_STAGE_CONFIG = 128,
        OP_STAGE_CALL = 129,
        OP_STAGE_END = 130,
        OP_RUN_BEGIN = 131,
        OP_RUN_END = 132,
        // `OP_RUN_BEGIN` source-set descriptor kinds.
        RUN_SET_PARENT = 0,
        RUN_SET_MEM = 1,
        // `OP_BLOB_GATHER` output modes and piece tags.
        GATHER_BYTES = 0,
        GATHER_BLOB = 1,
        GATHER_BLOB_IF_CHANGED = 2,
        PIECE_INLINE = 0,
        PIECE_LEN_INLINE = 1,
        PIECE_BLOB = 2,
        PIECE_LEN_BLOB = 3,
        PIECE_SLICE = 4,
        PIECE_BLOB_EQ = 5,
        // `OP_CACHE_*` raw-place sentinel and flag bits.
        CACHE_RAW = 255,
        CACHE_OWE = 1,
        CACHE_COUNT = 2,
        CACHE_PARALLEL = 4,
        CACHE_INLINE = 8,
        CACHE_INLINE_MASK = 16,
        PUT_INLINE = 0,
        PUT_FROM_BLOBS = 1,
        PUT_FREE_BLOBS = 2,
        PUT_KEEP_BLOBS = 4,
        PUT_BATCH = 8,
        PUT_MIXED = 16,
        MIXED_INLINE = 0,
        MIXED_BLOB = 1,
        MIXED_SLICE = 2,
        // `OP_KV_SLOT` sub-opcodes.
        SLOT_PUSH = 0,
        SLOT_GET = 1,
        // `OP_CLAIM` / `OP_CLAIM_FINISH` tags.
        CLAIM_WON = 0,
        CLAIM_HIT = 1,
        CLAIM_PART_INLINE = 0,
        CLAIM_PART_LEN_BLOB = 1,
        // `OP_SRC_READ` modes.
        SRC_MOD_BYTES = 0,
        SRC_MOD_BLOB_AND_BYTES = 1,
        SRC_SET_PATH = 2,
        SRC_MOD_META = 3,
        // `OP_RUNTIME` sub-opcodes.
        RT_WORK_ADD = 0,
        RT_TASK_BEGIN = 1,
        RT_TASK_END = 2,
        RT_ABORT = 3,
        RT_CACHE_COUNT = 4,
        RT_SPAN_BEGIN = 5,
        RT_SPAN_END = 6,
        RT_TRACE_EVENT = 7,
        // `JobSpec` payload encodings for `OP_STAGE_CALL`, `OP_PAR_MAP`, and `OP_POOL_SEND`.
        JOB_RAW = 0,
        JOB_BLOB = 1,
        JOB_HOLES = 2,
        // Output and coordinator flags for `OP_STAGE_CALL` and `OP_PAR_MAP`.
        RESULT_BYTES = 0,
        RESULT_BLOBS = 1,
        PAR_COORD = 2,
        STAGE_LEAF = 4,
        STAGE_POOL = 8,
    }
    u32 {
        READ_ALL = u32::MAX,
        READ_LEN_PREFIXED = u32::MAX - 1,
        READ_LEN = u32::MAX - 2,
    }
}

/// Per-job RAII state so cache misses and KV claims release cleanly on exit,
/// abort, or trap. Holds the run active for this job so host requests read it
/// directly with zero locking or refcount traffic.
pub(crate) struct JobCtx<'s> {
    pub(crate) run: Arc<RunState<'s>>,
    pub(crate) task_kind: String,
    pub(crate) name: String,
    _span: Option<hd_base::trace::Span>,
    spans: Vec<hd_base::trace::Span>,
    pub(crate) started: u64,
    pub(crate) depth: u8,
    claims: Vec<ClaimGuard>,
    owed: Vec<Owed<'s>>,
    pub(crate) failed: Option<NotImplemented>,
}

impl<'s> JobCtx<'s> {
    pub(crate) fn with_run(run: Arc<RunState<'s>>, depth: u8) -> Self {
        Self {
            run,
            task_kind: String::new(),
            name: String::new(),
            _span: None,
            spans: Vec::new(),
            started: 0,
            depth,
            claims: Vec::new(),
            owed: Vec::new(),
            failed: None,
        }
    }

    pub(crate) fn named(
        run: Arc<RunState<'s>>,
        task_kind: String,
        name: String,
        started: u64,
        depth: u8,
    ) -> Self {
        Self {
            task_kind,
            _span: Some(hd_base::trace::span("task", || name.clone())),
            started,
            name,
            ..Self::with_run(run, depth)
        }
    }
}

/// Factory creating a stage session for an opaque `slot: u8` when configured
/// via `OP_STAGE_CONFIG`.
pub(crate) type SlotFactory = Arc<dyn Fn(&[u8], usize) -> selfhost::Session + Send + Sync>;

#[derive(Default)]
struct StageSlot {
    factory: Option<SlotFactory>,
    session: Option<Arc<selfhost::Session>>,
}

/// What one run sees. Dropping it frees all that the run made.
pub(crate) struct RunState<'a> {
    pub(crate) blobs: Arc<BlobArena>,
    pub(crate) kv: KvBoard,
    pub(crate) sources: SourceState<'a>,
    pub(crate) text_blobs: OnceLock<Box<[OnceLock<u32>]>>,
}

/// Lifetime-free host resources shared across every stage slot of a run.
pub(crate) struct HostKeep {
    threads: usize,
    slots: RwLock<Vec<StageSlot>>,
    pub(crate) blobs: Arc<BlobArena>,
}

impl HostKeep {
    pub(crate) fn standard(threads: usize) -> Arc<Self> {
        let keep = Arc::new(Self::new(selfhost::Session::holding_driver(1), threads));
        keep.register_session(1, selfhost::Session::holding(threads));
        keep.register_slot(
            2,
            Arc::new(|init, n| selfhost::Session::holding_opt(n, Arc::from(init))),
        );
        keep.register_slot(3, Arc::new(|_, n| selfhost::Session::holding_code(n)));
        keep
    }

    pub(crate) fn new(stages: selfhost::Session, threads: usize) -> Self {
        Self {
            threads: threads.max(1),
            slots: RwLock::new(vec![StageSlot {
                factory: None,
                session: Some(Arc::new(stages)),
            }]),
            blobs: Arc::new(BlobArena::default()),
        }
    }

    /// Pre-registers a ready stage session in `slot` (instantiated lazily on
    /// first job).
    pub(crate) fn register_session(&self, slot: u8, session: selfhost::Session) {
        let idx = usize::from(slot);
        let mut g = wlock(&self.slots);
        if g.len() <= idx {
            g.resize_with(idx + 1, StageSlot::default);
        }
        g[idx].session = Some(Arc::new(session));
    }

    /// Registers an opaque stage-slot factory (unconfigured until
    /// `OP_STAGE_CONFIG` runs).
    pub(crate) fn register_slot(&self, slot: u8, factory: SlotFactory) {
        let idx = usize::from(slot);
        let mut g = wlock(&self.slots);
        if g.len() <= idx {
            g.resize_with(idx + 1, StageSlot::default);
        }
        g[idx].factory = Some(factory);
    }

    /// Configures `slot` with `init_bytes`, running its factory and dropping
    /// any previous session outside the slots lock.
    pub(crate) fn configure_slot(&self, slot: u8, init_bytes: &[u8]) -> Result<(), String> {
        let idx = usize::from(slot);
        let factory = rlock(&self.slots)
            .get(idx)
            .and_then(|s| s.factory.as_ref())
            .cloned()
            .ok_or_else(|| format!("stage slot {slot} is not available"))?;
        let next = Arc::new(factory(init_bytes, self.threads));
        let prev = {
            let mut g = wlock(&self.slots);
            g[idx].session.replace(next)
        };
        if let Some(old) = prev {
            old.end();
        }
        Ok(())
    }

    /// Returns the configured stage session for `slot`, releasing the read
    /// lock immediately.
    pub(crate) fn slot_session(&self, slot: u8) -> Result<Arc<selfhost::Session>, String> {
        rlock(&self.slots)
            .get(usize::from(slot))
            .and_then(|s| s.session.as_ref())
            .cloned()
            .ok_or_else(|| format!("stage slot {slot} is not configured"))
    }

    /// Drops idle instances of `slot` outside the slots lock.
    pub(crate) fn end_slot(&self, slot: u8) {
        let session = rlock(&self.slots)
            .get(usize::from(slot))
            .and_then(|s| s.session.as_ref())
            .cloned();
        if let Some(s) = session {
            s.end();
        }
    }

    pub(crate) fn end_stages(&self) {
        let all: Vec<Arc<selfhost::Session>> = rlock(&self.slots)
            .iter()
            .filter_map(|s| s.session.clone())
            .collect();
        for s in all {
            s.end();
        }
    }

    pub(crate) fn ended_by(&self, e: &NotImplemented) -> Option<bool> {
        let all: Vec<Arc<selfhost::Session>> = rlock(&self.slots)
            .iter()
            .filter_map(|s| s.session.clone())
            .collect();
        for s in all {
            if let Some(first) = s.ended_by(e) {
                return Some(first);
            }
        }
        None
    }
}

/// Coordinator-only context active while a coordinator instance is running.
pub(crate) struct CoordCtx<'s, 'a, 'scope> {
    pool: RefCell<PoolGuard<'s, 'a, 'scope>>,
    #[cfg(feature = "threads")]
    scope: Option<&'scope std::thread::Scope<'scope, 's>>,
    #[cfg(not(feature = "threads"))]
    scope: Option<&'scope ()>,
    own: RefCell<Option<JobCtx<'a>>>,
    pub(crate) depth: u8,
}

/// Unified per-run host serving coordinator and worker stages across all slots.
pub(crate) struct DriverHost<'a> {
    pub(crate) host: &'a Host<'a>,
    pub(crate) toolchains: Toolchains,
    pub(crate) keep: Arc<HostKeep>,
    pub(crate) root_run: Arc<RunState<'a>>,
    runs: RwLock<Vec<Arc<RunState<'a>>>>,
    changed_err: OnceLock<String>,
    pub(crate) stage_of: fn(&str) -> Stage,
    pub(crate) stage_stop: Mutex<Option<(Stage, NotImplemented)>>,
    aborted: AtomicBool,
    pub(crate) active_pool: Mutex<Option<Arc<PoolBoard>>>,
    pub(crate) counters: Mutex<Box<Counters>>,
}

impl<'a> DriverHost<'a> {
    pub(crate) fn new(
        host: &'a Host<'a>,
        toolchains: Toolchains,
        keep: Arc<HostKeep>,
        sets: Vec<&'a dyn SourceSet>,
        listed: Vec<Vec<SourceEntry>>,
        stage_of: fn(&str) -> Stage,
    ) -> Self {
        let root_run = Arc::new(RunState {
            blobs: Arc::clone(&keep.blobs),
            kv: KvBoard::default(),
            sources: SourceState::new(sets, listed),
            text_blobs: OnceLock::new(),
        });
        Self {
            host,
            toolchains,
            keep,
            root_run,
            runs: RwLock::default(),
            changed_err: OnceLock::new(),
            stage_of,
            stage_stop: Mutex::default(),
            aborted: AtomicBool::new(false),
            active_pool: Mutex::default(),
            counters: Mutex::default(),
        }
    }

    pub(crate) fn changed(&self) -> Option<&str> {
        self.changed_err
            .get()
            .map(String::as_str)
            .or_else(|| self.root_run.sources.changed())
    }

    pub(crate) fn should_stop_in(&self, run: &RunState<'a>) -> bool {
        self.host.std.has_read_errors()
            || self.changed().is_some()
            || run.sources.changed().is_some()
            || self.aborted.load(Ordering::Acquire)
    }

    pub(crate) fn record_stop(&self, stage: Stage, bug: NotImplemented) {
        lock(&self.stage_stop).get_or_insert((stage, bug));
        self.aborted.store(true, Ordering::Release);
        if let Some(board) = lock(&self.active_pool).as_ref() {
            board.abort();
        }
    }

    pub(crate) fn count_task(&self, kind: &str, started: u64) {
        let elapsed = self.host.clock.now_ns().saturating_sub(started);
        let mut c = lock(&self.counters);
        if let Some(n) = c.tasks.get_mut(kind) {
            *n += 1;
        } else {
            c.tasks.insert(kind.to_owned(), 1);
        }
        if let Some(ns) = c.stage_ns.get_mut(kind) {
            *ns += elapsed;
        } else {
            c.stage_ns.insert(kind.to_owned(), elapsed);
        }
    }

    /// Runs one worker or `OP_PAR_MAP` job on `held`, recording any host/stage
    /// failure and returning `None` if the run has stopped.
    pub(crate) fn run_stage_job(
        &self,
        held: &mut selfhost::Held<'_>,
        job: &mut JobCtx<'a>,
        payload: Vec<u8>,
        stage: Stage,
        label: &str,
        stage_label: &'static str,
    ) -> Option<Vec<u8>> {
        let res = hd_cache::task(|| {
            held.does(
                payload,
                &mut |req| self.serve_or_abort(None, job, stage_label, req),
                |why| {
                    NotImplemented::bug(
                        stage,
                        format!("the {stage_label} stage failed on {label}: {why}"),
                    )
                },
            )
        });
        let ans = match res {
            Ok(b) => Some(b),
            Err(e) => {
                self.record_stop(stage, e);
                None
            }
        };
        if let Some(bug) = job.failed.take() {
            self.record_stop(bug.stage, bug);
            return None;
        }
        ans.filter(|_| !self.should_stop_in(&job.run))
    }

    /// Runs `start` on slot 0's coordinator stage instance inside a thread scope
    /// so `OP_POOL_START` can safely spawn borrowed worker threads with zero `unsafe`.
    pub(crate) fn run_coordinator(&self, start: Vec<u8>) -> Result<Vec<u8>, NotImplemented> {
        let session = self.keep.slot_session(0).map_err(|why| {
            let stage = (self.stage_of)("");
            NotImplemented::bug(stage, format!("the stage: {why}"))
        })?;
        self.run_coord_nested(&session, Arc::clone(&self.root_run), 0, true, start)
    }

    /// Runs `start` in a nested coordinator frame at `depth` against a fresh
    /// single-instance session derived from `session`.
    pub(crate) fn run_coord_nested(
        &self,
        session: &selfhost::Session,
        run: Arc<RunState<'a>>,
        depth: u8,
        allow_pool: bool,
        start: Vec<u8>,
    ) -> Result<Vec<u8>, NotImplemented> {
        let coord_session = session.single();
        #[cfg(feature = "threads")]
        let res = if allow_pool && self.host.executor.threads() > 1 {
            std::thread::scope(|scope| {
                let coord = CoordCtx {
                    pool: RefCell::new(PoolGuard::new(self)),
                    scope: Some(scope),
                    own: RefCell::new(None),
                    depth,
                };
                let res = self.run_coord_in(&coord_session, run, start, &coord);
                coord.pool.into_inner().finish();
                res
            })
        } else {
            self.run_coord_serial(&coord_session, run, depth, start)
        };
        #[cfg(not(feature = "threads"))]
        let res = {
            let _ = allow_pool;
            self.run_coord_serial(&coord_session, run, depth, start)
        };
        coord_session.end();
        res
    }

    fn run_coord_serial(
        &self,
        stages: &selfhost::Session,
        run: Arc<RunState<'a>>,
        depth: u8,
        start: Vec<u8>,
    ) -> Result<Vec<u8>, NotImplemented> {
        let coord = CoordCtx {
            pool: RefCell::new(PoolGuard::new(self)),
            scope: None,
            own: RefCell::new(None),
            depth,
        };
        self.run_coord_in(stages, run, start, &coord)
    }

    fn run_coord_in<'s, 'scope>(
        &'s self,
        stages: &selfhost::Session,
        run: Arc<RunState<'a>>,
        start: Vec<u8>,
        coord: &CoordCtx<'s, 'a, 'scope>,
    ) -> Result<Vec<u8>, NotImplemented> {
        let base_runs = rlock(&self.runs).len();
        let stage_label = stages.label();
        let _span = hd_base::trace::span("phase", || "coordinator".to_owned());
        let (mut inst, mut rest) = (stages.hold()?, JobCtx::with_run(run, coord.depth));
        let res = hd_cache::task(|| {
            inst.does(
                start,
                &mut |req| {
                    let is_lifecycle = matches!(
                        req.first().copied(),
                        Some(op::OP_RUN_BEGIN | op::OP_RUN_END)
                    ) || (req.first() == Some(&op::OP_RUNTIME)
                        && matches!(
                            req.get(1).copied(),
                            Some(op::RT_TASK_BEGIN | op::RT_TASK_END)
                        ));
                    if is_lifecycle {
                        return self.serve_or_abort(Some(coord), &mut rest, stage_label, req);
                    }
                    let mut cur = coord.own.borrow_mut();
                    let job = cur.as_mut().unwrap_or(&mut rest);
                    self.serve_or_abort(Some(coord), job, stage_label, req)
                },
                |why| {
                    let cur = coord.own.borrow();
                    let (stage, name) = match cur.as_ref() {
                        Some(j) => ((self.stage_of)(&j.task_kind), j.name.as_str()),
                        None => ((self.stage_of)(""), "coordinator"),
                    };
                    NotImplemented::bug(
                        stage,
                        format!("the {stage_label} stage failed on the job `{name}`: {why}"),
                    )
                },
            )
        });
        for bug in [
            coord
                .own
                .borrow_mut()
                .take()
                .and_then(|mut j| j.failed.take()),
            rest.failed.take(),
        ]
        .into_iter()
        .flatten()
        {
            self.record_stop(bug.stage, bug);
        }
        let leftover: Vec<_> = wlock(&self.runs).drain(base_runs..).collect();
        for run in leftover.into_iter().rev() {
            if let Some(why) = run.sources.changed() {
                let _ = self.changed_err.set(why.to_owned());
            }
        }
        res
    }

    pub(crate) fn serve_or_abort<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        job: &mut JobCtx<'a>,
        stage_label: &'static str,
        req: &[u8],
    ) -> Vec<u8> {
        match self.serve(coord, job, req) {
            Ok(bytes) => bytes,
            Err(what) => {
                let stage = (self.stage_of)("");
                let bug =
                    NotImplemented::bug(stage, format!("the {stage_label} stage sent {what}"));
                job.failed.get_or_insert_with(|| bug.clone());
                self.record_stop(bug.stage, bug);
                Vec::new()
            }
        }
    }

    /// Dispatches one binary host request, returning `Err` on any unknown or
    /// malformed opcode, sub-opcode, or unauthorized coordinator-only request.
    pub(crate) fn serve<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        job: &mut JobCtx<'a>,
        req: &[u8],
    ) -> Result<Vec<u8>, String> {
        if req.is_empty() {
            return Err("an empty host request".to_owned());
        }
        let mut r = Reader::new(req);
        let opcode = r.u8();
        #[cfg(feature = "testing")]
        call_spy::note(opcode);
        let need_coord = || format!("coordinator-only request opcode {opcode} outside coordinator");
        match opcode {
            op::OP_BLOB_PUT => job.run.blobs.op_put(&mut r),
            op::OP_BLOB_READ => job.run.blobs.op_read(&mut r),
            op::OP_BLOB_GATHER => job.run.blobs.op_gather(&mut r),
            op::OP_BLOB_SPLIT => job.run.blobs.op_split(&mut r),
            op::OP_BLOB_FREE => job.run.blobs.op_free(&mut r),
            op::OP_BLOB_HASH => job.run.blobs.op_hash(&mut r),
            op::OP_BLOB_SCAN => job.run.blobs.op_scan(&mut r),
            op::OP_CACHE_GET => cache::op_get(
                self.host.store,
                &self.toolchains,
                &job.run.blobs,
                Some(&self.counters),
                &mut job.owed,
                &mut r,
            ),
            op::OP_CACHE_PUT => cache::op_put(
                self.host.store,
                &self.toolchains,
                &job.run.blobs,
                self.should_stop_in(&job.run),
                &mut r,
            ),
            op::OP_CACHE_ABANDON => cache::op_abandon(self.host.store, &mut r),
            op::OP_KV_GET => job.run.kv.op_get(&mut r),
            op::OP_KV_PUT => job.run.kv.op_put(&mut r),
            op::OP_KV_APPEND => job.run.kv.op_append(&mut r),
            op::OP_KV_TAIL => job.run.kv.op_tail(&mut r),
            op::OP_HKV_GET => job.run.kv.op_hget(&mut r),
            op::OP_HKV_PUT => job.run.kv.op_hput(&mut r),
            op::OP_KV_SLOT => job.run.kv.op_slot(&mut r),
            op::OP_CLAIM => job.run.kv.op_claim(&mut job.claims, &mut r),
            op::OP_CLAIM_FINISH => {
                KvBoard::op_claim_finish(&job.run.blobs, &mut job.claims, &mut r)
            }
            op::OP_CLAIM_EVICT => job.run.kv.op_claim_evict(&mut r),
            op::OP_SRC_BIND => {
                let _ = coord.ok_or_else(need_coord)?;
                job.run.sources.op_bind(&job.run.text_blobs, &mut r)
            }
            op::OP_SRC_LIST => job.run.sources.op_list(&mut r),
            op::OP_SRC_READ => job
                .run
                .sources
                .op_read(&job.run.blobs, &job.run.text_blobs, &mut r),
            op::OP_SRC_STATUS if r.at_end() => Ok(if self.should_stop_in(&job.run) {
                vec![1]
            } else {
                Vec::new()
            }),
            op::OP_SRC_STATUS => Err("a malformed OP_SRC_STATUS request".to_owned()),
            op::OP_PAR_MAP => {
                let co = coord.ok_or_else(need_coord)?;
                pool::op_par_map(self, co, &job.run, &mut r)
            }
            op::OP_POOL_START => {
                let co = coord.ok_or_else(need_coord)?;
                co.pool
                    .borrow_mut()
                    .op_start(co.scope, &job.run, co.depth, &mut r)
            }
            op::OP_POOL_SEND => coord.ok_or_else(need_coord)?.pool.borrow().op_send(&mut r),
            op::OP_POOL_WAIT => coord.ok_or_else(need_coord)?.pool.borrow().op_wait(&mut r),
            op::OP_POOL_END => coord
                .ok_or_else(need_coord)?
                .pool
                .borrow_mut()
                .op_end(&mut r),
            op::OP_STAGE_CONFIG => {
                let _ = coord.ok_or_else(need_coord)?;
                let (slot, init_bytes) = (r.u8(), r.blob());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_STAGE_CONFIG request".to_owned());
                }
                self.keep.configure_slot(slot, init_bytes)?;
                Ok(Vec::new())
            }
            op::OP_STAGE_END => {
                let _ = coord.ok_or_else(need_coord)?;
                let slot = r.u8();
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_STAGE_END request".to_owned());
                }
                self.keep.end_slot(slot);
                Ok(Vec::new())
            }
            op::OP_RUN_BEGIN => self.op_run_begin(coord.ok_or_else(need_coord)?, job, &mut r),
            op::OP_RUN_END => self.op_run_end(coord.ok_or_else(need_coord)?, job, &mut r),
            op::OP_STAGE_CALL => self.op_stage_call(coord, &job.run, job.depth, &mut r),
            op::OP_RUNTIME => self.op_runtime(coord, job, &mut r),
            other => Err(format!("an unknown host request opcode {other}")),
        }
    }

    fn op_run_begin(
        &self,
        coord: &CoordCtx<'_, 'a, '_>,
        job: &mut JobCtx<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        if coord.pool.borrow().is_active() {
            return Err("OP_RUN_BEGIN called while a worker pool is active".to_owned());
        }
        let sources = job.run.sources.child_for_run(r)?;
        let shared_ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_RUN_BEGIN request".to_owned());
        }
        let shared = job.run.blobs.get_many(&shared_ids)?;
        let child = Arc::new(RunState {
            blobs: Arc::new(BlobArena::default()),
            kv: KvBoard::default(),
            sources,
            text_blobs: OnceLock::new(),
        });
        let child_ids = child.blobs.push_blobs(shared);
        let mut g = wlock(&self.runs);
        if g.len() + 1 >= MAX_RUN_DEPTH {
            return Err(format!(
                "OP_RUN_BEGIN nesting depth limit ({MAX_RUN_DEPTH}) exceeded"
            ));
        }
        g.push(Arc::clone(&child));
        drop(g);
        if let Some(own) = coord.own.borrow_mut().as_mut() {
            own.run = Arc::clone(&child);
        }
        job.run = child;
        Ok(encode_u32s(&child_ids))
    }

    fn op_run_end(
        &self,
        coord: &CoordCtx<'_, 'a, '_>,
        job: &mut JobCtx<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let keep_ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_RUN_END request".to_owned());
        }
        if coord.pool.borrow().is_active() {
            return Err("OP_RUN_END called while a worker pool is active".to_owned());
        }
        let (ended, kept, parent) = {
            let mut g = wlock(&self.runs);
            let Some(child) = g.last() else {
                return Err("OP_RUN_END without matching OP_RUN_BEGIN".to_owned());
            };
            let kept = child.blobs.get_many(&keep_ids)?;
            let ended = g.pop();
            let parent = g
                .last()
                .map_or_else(|| Arc::clone(&self.root_run), Arc::clone);
            (ended, kept, parent)
        };
        if let Some(own) = coord.own.borrow_mut().as_mut() {
            own.run = Arc::clone(&parent);
        }
        job.run = Arc::clone(&parent);
        if let Some(ended) = ended {
            if let Some(why) = ended.sources.changed() {
                let _ = self.changed_err.set(why.to_owned());
            }
            drop(ended);
        }
        Ok(encode_u32s(&parent.blobs.push_blobs(kept)))
    }

    fn op_stage_call<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        run: &Arc<RunState<'a>>,
        job_depth: u8,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let (slot, result_mode) = (r.u8(), r.u8());
        if result_mode & !(op::RESULT_BLOBS | op::STAGE_LEAF | op::STAGE_POOL) != 0 {
            return Err(format!(
                "an unknown OP_STAGE_CALL result mode {result_mode}"
            ));
        }
        let is_leaf = result_mode & op::STAGE_LEAF != 0;
        let use_pool = result_mode & op::STAGE_POOL != 0;
        if !is_leaf && coord.is_none() {
            return Err(format!(
                "coordinator-only request opcode {} outside coordinator",
                op::OP_STAGE_CALL
            ));
        }
        let spec = pool::read_job_spec(r)?;
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_STAGE_CALL request".to_owned());
        }
        let depth = coord.map_or(job_depth, |c| c.depth);
        if depth >= MAX_STAGE_DEPTH {
            return Err(format!(
                "OP_STAGE_CALL nesting depth limit ({MAX_STAGE_DEPTH}) exceeded"
            ));
        }
        let session = self.keep.slot_session(slot)?;
        let payload = spec.materialize(&run.blobs)?;
        let reply = if is_leaf {
            let mut held = match session.hold() {
                Ok(h) => h,
                Err(bug) => {
                    self.record_stop(bug.stage, bug);
                    return Ok(vec![0]);
                }
            };
            let mut leaf_job = JobCtx::with_run(Arc::clone(run), depth + 1);
            let default_stage = (self.stage_of)("");
            let Some(bytes) = self.run_stage_job(
                &mut held,
                &mut leaf_job,
                payload,
                default_stage,
                "a stage call",
                session.label(),
            ) else {
                return Ok(vec![0]);
            };
            bytes
        } else {
            let run = || self.run_coord_nested(&session, Arc::clone(run), depth + 1, true, payload);
            #[cfg(feature = "threads")]
            let res = if use_pool && self.host.executor.threads() > 1 {
                crate::sched::pool::run(self.host.executor.threads(), |_| run())
            } else {
                run()
            };
            #[cfg(not(feature = "threads"))]
            let res = {
                let _ = use_pool;
                run()
            };
            match res {
                Ok(bytes) => bytes,
                Err(bug) => {
                    self.record_stop(bug.stage, bug);
                    return Ok(vec![0]);
                }
            }
        };
        if self.should_stop_in(run) {
            return Ok(vec![0]);
        }
        if result_mode & op::RESULT_BLOBS != op::RESULT_BYTES {
            let len = u32_of(reply.len());
            let id = run.blobs.push_owned(reply);
            let mut w = Writer::default();
            w.u8(1);
            w.u32(id);
            w.u32(len);
            return Ok(w.bytes);
        }
        let mut out = Vec::with_capacity(1 + reply.len());
        out.push(1);
        out.extend_from_slice(&reply);
        Ok(out)
    }

    fn op_runtime<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        job: &mut JobCtx<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        match r.u8() {
            op::RT_WORK_ADD => {
                let (idx, delta) = (r.u8(), r.u64());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_WORK_ADD request".to_owned());
                }
                let Some(&counter) = Counter::ALL.get(usize::from(idx)) else {
                    return Err(format!(
                        "an out-of-range work counter index {idx} in RT_WORK_ADD"
                    ));
                };
                add(counter, delta);
                Ok(Vec::new())
            }
            op::RT_TASK_BEGIN => {
                let co = coord.ok_or_else(|| {
                    "coordinator-only RT_TASK_BEGIN outside coordinator".to_owned()
                })?;
                let (task_kind, name) = (r.str().to_owned(), r.str().to_owned());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_TASK_BEGIN request".to_owned());
                }
                if task_kind.is_empty() {
                    return Err("an empty task kind in RT_TASK_BEGIN".to_owned());
                }
                *co.own.borrow_mut() = Some(JobCtx::named(
                    Arc::clone(&job.run),
                    task_kind,
                    name,
                    self.host.clock.now_ns(),
                    co.depth,
                ));
                Ok(Vec::new())
            }
            op::RT_TASK_END => {
                let co = coord
                    .ok_or_else(|| "coordinator-only RT_TASK_END outside coordinator".to_owned())?;
                if !r.at_end() {
                    return Err("a malformed RT_TASK_END request".to_owned());
                }
                let ok = co.own.borrow_mut().take().is_some_and(|mut j| {
                    if let Some(bug) = j.failed.take() {
                        self.record_stop(bug.stage, bug);
                        return false;
                    }
                    if self.should_stop_in(&j.run) {
                        return false;
                    }
                    self.count_task(&j.task_kind, j.started);
                    true
                });
                Ok(if ok { vec![1] } else { Vec::new() })
            }
            op::RT_ABORT => {
                let (stage_name, msg) = (r.str().to_owned(), r.str().to_owned());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_ABORT request".to_owned());
                }
                if stage_name.is_empty() {
                    return Err("an empty stage name in RT_ABORT".to_owned());
                }
                let stage = (self.stage_of)(&stage_name);
                self.record_stop(stage, NotImplemented::bug(stage, msg));
                Ok(Vec::new())
            }
            op::RT_CACHE_COUNT => {
                let (kind_tag, hits, misses) = (r.u8(), r.u32() as usize, r.u32() as usize);
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_CACHE_COUNT request".to_owned());
                }
                let Some(&kind) = hd_cache::EntryKind::ALL.get(usize::from(kind_tag)) else {
                    return Err(format!(
                        "an unknown cache entry kind {kind_tag} in RT_CACHE_COUNT"
                    ));
                };
                let total = hits + misses;
                if total > 0 {
                    add(Counter::EntryLookups, total as u64);
                    let mut c = lock(&self.counters);
                    if hits > 0 {
                        *c.hits.entry(kind.as_str()).or_default() += hits;
                    }
                    if misses > 0 {
                        *c.misses.entry(kind.as_str()).or_default() += misses;
                    }
                }
                Ok(Vec::new())
            }
            op::RT_SPAN_BEGIN => {
                let name = r.str();
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_SPAN_BEGIN request".to_owned());
                }
                job.spans
                    .push(hd_base::trace::span("phase", || name.to_owned()));
                Ok(Vec::new())
            }
            op::RT_SPAN_END => {
                if !r.at_end() {
                    return Err("a malformed RT_SPAN_END request".to_owned());
                }
                job.spans.pop();
                Ok(Vec::new())
            }
            op::RT_TRACE_EVENT => {
                let (cat_tag, name) = (r.u8(), r.str());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_TRACE_EVENT request".to_owned());
                }
                let cat = match cat_tag {
                    0 => "phase",
                    1 => "task",
                    2 => "made",
                    _ => "read",
                };
                drop(hd_base::trace::span(cat, || name.to_owned()));
                Ok(Vec::new())
            }
            other => Err(format!("an unknown OP_RUNTIME sub-opcode {other}")),
        }
    }
}

/// Raw outcome of a single coordinator run over [`DriverHost`].
pub struct RawDriverOut {
    pub reply: Vec<u8>,
    pub blobs: Arc<BlobArena>,
    pub stage_stop: Option<(Stage, NotImplemented)>,
    pub changed: Option<String>,
    pub std_err: bool,
    pub counters: Counters,
}

fn encode_u32s(ids: &[u32]) -> Vec<u8> {
    let mut w = Writer {
        bytes: Vec::with_capacity(4 + ids.len() * 4),
    };
    w.len_of(ids);
    for &id in ids {
        w.u32(id);
    }
    w.bytes
}

/// Runs one raw coordinator request over [`DriverHost`] with the standard
/// compiler stage slots (0 = coordinator, 1 = front, 2 = opt, 3 = code, and in
/// a test build 4 = the view of a body) and pre-registered `extra_blobs` in the
/// root `BlobArena`.
pub fn run_raw<'a>(
    host: &'a Host<'a>,
    toolchains: Toolchains,
    sets: Vec<&'a dyn SourceSet>,
    listed: Vec<Vec<SourceEntry>>,
    extra_blobs: &[Arc<[u8]>],
    build_req: impl FnOnce(&[u32]) -> Vec<u8>,
) -> RawDriverOut {
    host.store.runs(&toolchains.all());
    let threads = host.executor.threads().max(1);
    let keep = HostKeep::standard(threads);
    #[cfg(feature = "testing")]
    keep.register_session(4, selfhost::Session::holding_tir_view(threads));
    let extra_ids: Vec<u32> = extra_blobs
        .iter()
        .map(|b| keep.blobs.push(CacheSection::whole(Arc::clone(b))))
        .collect();
    let req = build_req(&extra_ids);
    let driver = DriverHost::new(
        host,
        toolchains,
        Arc::clone(&keep),
        sets,
        listed,
        crate::stage_of,
    );
    let reply = driver.run_coordinator(req);
    keep.end_stages();
    RawDriverOut {
        stage_stop: lock(&driver.stage_stop)
            .take()
            .or_else(|| reply.as_ref().err().cloned().map(|e| (e.stage, e))),
        changed: driver.changed().map(str::to_owned),
        std_err: host.std.has_read_errors(),
        counters: std::mem::take(&mut *lock(&driver.counters)),
        reply: reply.unwrap_or_default(),
        blobs: Arc::clone(&keep.blobs),
    }
}

/// Thin test-only harness exposing `DriverHost` RPC dispatch to `tests/unit/`
/// so all assertions live in integration tests rather than `src/`.
#[cfg(feature = "testing")]
pub struct TestHost<'a> {
    driver: DriverHost<'a>,
    job: JobCtx<'a>,
}

#[cfg(feature = "testing")]
impl<'a> TestHost<'a> {
    #[must_use]
    pub fn new(host: &'a Host<'a>) -> Self {
        let threads = host.executor.threads().max(1);
        let keep = Arc::new(HostKeep::new(selfhost::Session::holding(threads), threads));
        let driver = DriverHost::new(
            host,
            Toolchains::one(hd_base::Hash128(1)),
            keep,
            Vec::new(),
            Vec::new(),
            |_| Stage::UnitGraph,
        );
        let job = JobCtx::with_run(Arc::clone(&driver.root_run), 0);
        Self { driver, job }
    }

    /// Pushes `bytes` directly into the active `BlobArena` so tests can inspect
    /// `Arc::strong_count` across `OP_BLOB_FREE`.
    #[must_use]
    pub fn push_arc(&self, bytes: Arc<[u8]>) -> u32 {
        self.job.run.blobs.push(crate::CacheSection::whole(bytes))
    }

    /// Reads raw bytes of `id` directly from the active `BlobArena`.
    pub fn blob_bytes(&self, id: u32) -> Result<Vec<u8>, String> {
        Ok(self.job.run.blobs.get(id)?.as_bytes().to_vec())
    }

    /// Number of currently live non-empty blobs in the root `BlobArena`.
    #[must_use]
    pub fn live_blob_count(&self) -> usize {
        self.driver.root_run.blobs.live_count()
    }

    /// Serves one raw request on the current job context.
    pub fn serve(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        self.driver.serve(None, &mut self.job, req)
    }

    /// Serves one raw request inside a coordinator context at nesting depth `0`.
    pub fn serve_coord(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let coord = CoordCtx {
            pool: RefCell::new(PoolGuard::new(&self.driver)),
            scope: None,
            own: RefCell::new(None),
            depth: 0,
        };
        self.driver.serve(Some(&coord), &mut self.job, req)
    }

    /// Registers a custom test stage factory for `slot`.
    pub fn register_slot(&self, slot: u8, make: selfhost::CustomStageMaker) {
        self.driver.keep.register_slot(
            slot,
            Arc::new(move |init, threads| {
                selfhost::Session::holding_custom(
                    threads.max(1),
                    Arc::from(init),
                    Arc::clone(&make),
                )
            }),
        );
    }

    /// Runs a full coordinator job on `slot` inside a real thread scope so
    /// tests can exercise `OP_STAGE_CALL` nesting and `OP_POOL_*` end to end.
    pub fn run_slot_coordinator(&self, slot: u8, start: Vec<u8>) -> Result<Vec<u8>, String> {
        let session = self.driver.keep.slot_session(slot)?;
        let res = self
            .driver
            .run_coord_nested(&session, Arc::clone(&self.driver.root_run), 0, true, start)
            .map_err(|e| e.what);
        if let Some((_, bug)) = lock(&self.driver.stage_stop).take() {
            return Err(bug.what);
        }
        res
    }

    /// Drops the current `JobCtx` (releasing any unfinished `Owed` / `ClaimGuard`
    /// RAII guards) and replaces it with a fresh one.
    pub fn reset_job(&mut self) {
        self.job = JobCtx::with_run(Arc::clone(&self.job.run), 0);
    }
}

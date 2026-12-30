//! Unified, domain-agnostic `DriverHost` boundary (#3384, Pieces 15–17).
//!
//! Provides opaque binary services to self-hosted compiler coordinators and
//! workers without referencing any compiler domain type (`TIR`, `Iface`,
//! `Body`, `Diag`, `Skim`):
//! - [`blobs`]: zero-copy [`BlobArena`] (`put`, `read`, `gather`, `split`, `free`)
//! - [`cache`]: [`hd_cache::CacheStore`] access with `par_map` and RAII `Owed` claims
//! - [`kv`]: namespace-keyed shared board, append logs, and RAII condvar claims
//! - [`sources`]: uniform `set_id`-indexed source sets, lazy `Texts`, and std index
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
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use hd_base::wire::Reader;
use hd_base::work::{Counter, add};
use hd_base::{Hash128, NotImplemented, Stage};
use hd_project::{SourceEntry, SourceSet};

use blobs::BlobArena;
use cache::Owed;
use kv::{ClaimGuard, KvBoard};
use pool::{PoolBoard, PoolGuard};
use sources::SourceState;

use crate::{Counters, Host, Texts, lock, selfhost};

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
        // Request opcodes (1..=29, disjoint from ASCII text commands `>= 0x20`).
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
        OP_SRC_SKIM = 19,
        OP_SRC_STATUS = 20,
        OP_STD_INDEX_GET = 21,
        OP_STD_INDEX_PUT = 22,
        OP_PAR_MAP = 23,
        OP_POOL_START = 24,
        OP_POOL_SEND = 25,
        OP_POOL_WAIT = 26,
        OP_POOL_END = 27,
        OP_RUNTIME = 28,
        OP_EXT = 29,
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
        // `OP_CACHE_*` entry kinds and flag bits.
        KIND_PARSE = 0,
        KIND_CHECK = 1,
        KIND_LINT = 2,
        KIND_USES = 3,
        KIND_GRAPH = 4,
        KIND_PLACE = 5,
        CACHE_OWE = 1,
        CACHE_COUNT = 2,
        CACHE_PARALLEL = 4,
        PUT_INLINE = 0,
        PUT_FROM_BLOBS = 1,
        PUT_FREE_BLOBS = 2,
        // `OP_CLAIM` result tags and `OP_SRC_READ` modes.
        CLAIM_WON = 0,
        CLAIM_HIT = 1,
        SRC_MOD_BYTES = 0,
        SRC_MOD_BLOB_AND_BYTES = 1,
        SRC_SET_PATH = 2,
        // `OP_RUNTIME` sub-opcodes, work counter tags, and task tags.
        RT_WORK_ADD = 0,
        RT_TASK_BEGIN = 1,
        RT_TASK_END = 2,
        RT_ABORT = 3,
        WORK_DISCOVERED_FILES = 0,
        WORK_STAGE_JOBS = 1,
        WORK_STAGE_PARSES = 2,
        WORK_STAGE_IFACES = 3,
        WORK_STAGE_INTERFACES = 4,
        WORK_STAGE_BODIES = 5,
        WORK_LEXED_BYTES = 6,
        TASK_PARSE = 0,
        TASK_UNIT_IFACE = 1,
        TASK_HEADER_CHECK = 2,
        TASK_MODULE_PREP = 3,
        TASK_TOGETHER = 4,
        TASK_UNIT_GRAPH = 5,
    }
    u32 {
        READ_ALL = u32::MAX,
        READ_LEN_PREFIXED = u32::MAX - 1,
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
        op::WORK_LEXED_BYTES => Some(Counter::LexedBytes),
        _ => None,
    }
}

pub(crate) fn task_meta(tag: u8) -> Result<(&'static str, Stage), String> {
    match tag {
        op::TASK_PARSE => Ok(("Parse", Stage::Parse)),
        op::TASK_UNIT_IFACE => Ok(("UnitIface", Stage::UnitIface)),
        op::TASK_HEADER_CHECK => Ok(("HeaderCheck", Stage::HeaderCheck)),
        op::TASK_MODULE_PREP => Ok(("ModulePrep", Stage::Body)),
        op::TASK_TOGETHER => Ok(("Together", Stage::PackageResult)),
        op::TASK_UNIT_GRAPH => Ok(("UnitGraph", Stage::UnitGraph)),
        other => Err(format!("an unknown task kind tag {other}")),
    }
}

/// Optional domain extension handler for `OP_EXT` (e.g. lazy REPL `Session`).
pub(crate) type ExtHandler<'a> =
    dyn Fn(&BlobArena, &mut Reader<'_>) -> Result<Vec<u8>, String> + Send + Sync + 'a;

/// Per-job RAII state so cache misses and KV claims release cleanly on exit,
/// abort, or trap.
#[derive(Default)]
pub(crate) struct JobCtx<'s> {
    pub(crate) task_kind: u8,
    pub(crate) name: String,
    _span: Option<hd_base::trace::Span>,
    pub(crate) started: u64,
    claims: Vec<ClaimGuard>,
    owed: Vec<Owed<'s>>,
    pub(crate) failed: Option<NotImplemented>,
}

impl JobCtx<'_> {
    pub(crate) fn named(task_kind: u8, name: String, started: u64) -> Self {
        Self {
            task_kind,
            _span: Some(hd_base::trace::span("task", || name.clone())),
            started,
            name,
            ..Self::default()
        }
    }
}

/// Lifetime-free host resources kept on `Run` for lazy post-front calls.
pub(crate) struct HostKeep {
    pub(crate) stages: selfhost::Session,
    pub(crate) blobs: BlobArena,
    pub(crate) kv: KvBoard,
}

impl HostKeep {
    pub(crate) fn new(threads: usize) -> Self {
        Self {
            stages: selfhost::Session::holding(threads),
            blobs: BlobArena::default(),
            kv: KvBoard::default(),
        }
    }

    pub(crate) fn end_stages(&self) {
        self.stages.end();
    }

    pub(crate) fn ended_by(&self, e: &NotImplemented) -> Option<bool> {
        self.stages.ended_by(e)
    }

    /// Runs one post-coordinator stage job against this `HostKeep`'s blobs and
    /// KV board (`template_plans`, `declaration_slot`, `node`).
    pub(crate) fn post_job<R>(
        self: &Arc<Self>,
        host: &Host<'_>,
        toolchain: Hash128,
        texts: &Texts<'_>,
        ext: Option<Box<ExtHandler<'_>>>,
        f: impl FnOnce(
            &mut selfhost::Held<'_>,
            &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<R, NotImplemented>,
    ) -> Result<R, NotImplemented> {
        let driver = DriverHost::with_sources(
            host,
            toolchain,
            Arc::clone(self),
            SourceState::from_texts(texts.clone()),
            ext,
        );
        let (mut inst, mut job) = (self.stages.hold()?, JobCtx::default());
        let ran = f(&mut inst, &mut |req| {
            driver.serve_or_abort(None, &mut job, req)
        });
        job.failed.take().map_or(ran, Err)
    }
}

/// Coordinator-only context active while the coordinator instance is running.
pub(crate) struct CoordCtx<'s, 'a, 'scope> {
    pool: RefCell<PoolGuard<'s, 'a, 'scope>>,
    #[cfg(feature = "threads")]
    scope: Option<&'scope std::thread::Scope<'scope, 's>>,
    #[cfg(not(feature = "threads"))]
    scope: Option<&'scope ()>,
    own: RefCell<Option<JobCtx<'a>>>,
}

/// Unified per-run host serving coordinator, parallel workers, and post-front
/// stage jobs.
pub(crate) struct DriverHost<'a> {
    pub(crate) host: &'a Host<'a>,
    pub(crate) toolchain: Hash128,
    pub(crate) keep: Arc<HostKeep>,
    pub(crate) sources: SourceState<'a>,
    ext: Option<Box<ExtHandler<'a>>>,
    pub(crate) stage_stop: Mutex<Option<(Stage, NotImplemented)>>,
    aborted: AtomicBool,
    pub(crate) active_pool: Mutex<Option<Arc<PoolBoard>>>,
    pub(crate) counters: Mutex<Box<Counters>>,
}

impl<'a> DriverHost<'a> {
    pub(crate) fn new(
        host: &'a Host<'a>,
        toolchain: Hash128,
        keep: Arc<HostKeep>,
        sets: Vec<&'a dyn SourceSet>,
        listed: Vec<Vec<SourceEntry>>,
        ext: Option<Box<ExtHandler<'a>>>,
    ) -> Self {
        Self::with_sources(host, toolchain, keep, SourceState::new(sets, listed), ext)
    }

    fn with_sources(
        host: &'a Host<'a>,
        toolchain: Hash128,
        keep: Arc<HostKeep>,
        sources: SourceState<'a>,
        ext: Option<Box<ExtHandler<'a>>>,
    ) -> Self {
        Self {
            host,
            toolchain,
            keep,
            sources,
            ext,
            stage_stop: Mutex::default(),
            aborted: AtomicBool::new(false),
            active_pool: Mutex::default(),
            counters: Mutex::default(),
        }
    }

    pub(crate) fn stop_err(&self) -> bool {
        self.host.std.has_read_errors() || self.sources.changed().is_some()
    }

    pub(crate) fn should_stop(&self) -> bool {
        self.stop_err() || self.aborted.load(Ordering::Acquire)
    }

    pub(crate) fn record_stop(&self, stage: Stage, bug: NotImplemented) {
        lock(&self.stage_stop).get_or_insert((stage, bug));
        self.aborted.store(true, Ordering::Release);
        if let Some(board) = lock(&self.active_pool).as_ref() {
            board.abort();
        }
    }

    pub(crate) fn count_task(&self, kind: &'static str, started: u64) {
        let mut c = lock(&self.counters);
        *c.tasks.entry(kind).or_default() += 1;
        *c.stage_ns.entry(kind).or_default() += self.host.clock.now_ns().saturating_sub(started);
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
    ) -> Option<Vec<u8>> {
        let res = hd_cache::task(|| {
            held.does(
                payload,
                &mut |req| self.serve_or_abort(None, job, req),
                |why| {
                    NotImplemented::bug(stage, format!("the front stage failed on {label}: {why}"))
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
        ans.filter(|_| !self.should_stop())
    }

    /// Runs `start` on a coordinator stage instance inside a thread scope so
    /// `OP_POOL_START` can safely spawn borrowed worker threads with zero `unsafe`.
    pub(crate) fn run_coordinator(&self, start: Vec<u8>) -> Result<Vec<u8>, NotImplemented> {
        let threads = self.host.executor.threads();
        let looping = (threads > 1).then(|| selfhost::Session::holding(1));
        let stages = looping.as_ref().unwrap_or(&self.keep.stages);
        #[cfg(feature = "threads")]
        let res = if threads > 1 {
            std::thread::scope(|scope| {
                let coord = CoordCtx {
                    pool: RefCell::new(PoolGuard::new(self)),
                    scope: Some(scope),
                    own: RefCell::new(None),
                };
                let res = self.run_coord_in(stages, start, &coord);
                coord.pool.into_inner().finish();
                res
            })
        } else {
            self.run_coord_serial(stages, start)
        };
        #[cfg(not(feature = "threads"))]
        let res = self.run_coord_serial(stages, start);
        if let Some(l) = &looping {
            l.end();
        }
        res
    }

    fn run_coord_serial(
        &self,
        stages: &selfhost::Session,
        start: Vec<u8>,
    ) -> Result<Vec<u8>, NotImplemented> {
        let coord = CoordCtx {
            pool: RefCell::new(PoolGuard::new(self)),
            scope: None,
            own: RefCell::new(None),
        };
        self.run_coord_in(stages, start, &coord)
    }

    fn run_coord_in<'s, 'scope>(
        &'s self,
        stages: &selfhost::Session,
        start: Vec<u8>,
        coord: &CoordCtx<'s, 'a, 'scope>,
    ) -> Result<Vec<u8>, NotImplemented> {
        let _span = hd_base::trace::span("phase", || "graph".to_owned());
        let (mut inst, mut rest) = (stages.hold()?, JobCtx::default());
        let res = hd_cache::task(|| {
            inst.does(
                start,
                &mut |req| {
                    let is_lifecycle = req.first() == Some(&op::OP_RUNTIME)
                        && matches!(
                            req.get(1).copied(),
                            Some(op::RT_TASK_BEGIN | op::RT_TASK_END)
                        );
                    if is_lifecycle {
                        return self.serve_or_abort(Some(coord), &mut rest, req);
                    }
                    let mut cur = coord.own.borrow_mut();
                    let job = cur.as_mut().unwrap_or(&mut rest);
                    self.serve_or_abort(Some(coord), job, req)
                },
                |why| {
                    let cur = coord.own.borrow();
                    let (stage, name) = match cur.as_ref() {
                        Some(j) => (
                            task_meta(j.task_kind).map_or(Stage::UnitGraph, |(_, s)| s),
                            j.name.as_str(),
                        ),
                        None => (Stage::UnitGraph, "graph"),
                    };
                    NotImplemented::bug(
                        stage,
                        format!("the front stage failed on the job `{name}`: {why}"),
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
        res
    }

    pub(crate) fn serve_or_abort<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        job: &mut JobCtx<'a>,
        req: &[u8],
    ) -> Vec<u8> {
        match self.serve(coord, job, req) {
            Ok(bytes) => bytes,
            Err(what) => {
                let bug =
                    NotImplemented::bug(Stage::UnitGraph, format!("the front stage sent {what}"));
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
        let need_coord = || format!("coordinator-only request opcode {opcode} outside coordinator");
        match opcode {
            op::OP_BLOB_PUT => self.keep.blobs.op_put(&mut r),
            op::OP_BLOB_READ => self.keep.blobs.op_read(&mut r),
            op::OP_BLOB_GATHER => self.keep.blobs.op_gather(&mut r),
            op::OP_BLOB_SPLIT => self.keep.blobs.op_split(&mut r),
            op::OP_BLOB_FREE => self.keep.blobs.op_free(&mut r),
            op::OP_CACHE_GET => cache::op_get(
                self.host.store,
                self.toolchain,
                &self.keep.blobs,
                Some(&self.counters),
                &mut job.owed,
                &mut r,
            ),
            op::OP_CACHE_PUT => cache::op_put(
                self.host.store,
                self.toolchain,
                &self.keep.blobs,
                self.should_stop(),
                &mut r,
            ),
            op::OP_CACHE_ABANDON => cache::op_abandon(self.host.store, &mut r),
            op::OP_KV_GET => self.keep.kv.op_get(&mut r),
            op::OP_KV_PUT => self.keep.kv.op_put(&mut r),
            op::OP_KV_APPEND => self.keep.kv.op_append(&mut r),
            op::OP_KV_TAIL => self.keep.kv.op_tail(&mut r),
            op::OP_CLAIM => self.keep.kv.op_claim(&mut job.claims, &mut r),
            op::OP_CLAIM_FINISH => KvBoard::op_claim_finish(&mut job.claims, &mut r),
            op::OP_CLAIM_EVICT => self.keep.kv.op_claim_evict(&mut r),
            op::OP_SRC_BIND => {
                let _ = coord.ok_or_else(need_coord)?;
                self.sources.op_bind(&mut r)
            }
            op::OP_SRC_LIST => self.sources.op_list(&mut r),
            op::OP_SRC_READ => self.sources.op_read(&self.keep.blobs, &mut r),
            op::OP_SRC_SKIM => {
                let _ = coord.ok_or_else(need_coord)?;
                self.sources.op_skim(&mut r)
            }
            op::OP_SRC_STATUS if r.at_end() => Ok(if self.should_stop() {
                vec![1]
            } else {
                Vec::new()
            }),
            op::OP_SRC_STATUS => Err("a malformed OP_SRC_STATUS request".to_owned()),
            op::OP_STD_INDEX_GET => sources::op_std_index_get(self.host.std, &mut r),
            op::OP_STD_INDEX_PUT => sources::op_std_index_put(self.host.std, &mut r),
            op::OP_PAR_MAP => {
                let _ = coord.ok_or_else(need_coord)?;
                pool::op_par_map(self, &mut r)
            }
            op::OP_POOL_START => {
                let co = coord.ok_or_else(need_coord)?;
                co.pool.borrow_mut().op_start(co.scope, &mut r)
            }
            op::OP_POOL_SEND => coord.ok_or_else(need_coord)?.pool.borrow().op_send(&mut r),
            op::OP_POOL_WAIT => coord.ok_or_else(need_coord)?.pool.borrow().op_wait(&mut r),
            op::OP_POOL_END => coord
                .ok_or_else(need_coord)?
                .pool
                .borrow_mut()
                .op_end(&mut r),
            op::OP_RUNTIME => self.op_runtime(coord, &mut r),
            op::OP_EXT => self
                .ext
                .as_deref()
                .ok_or_else(|| "OP_EXT with no extension handler installed".to_owned())?(
                &self.keep.blobs,
                &mut r,
            ),
            other => Err(format!("an unknown host request opcode {other}")),
        }
    }

    fn op_runtime<'s>(
        &'s self,
        coord: Option<&CoordCtx<'s, 'a, '_>>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        match r.u8() {
            op::RT_WORK_ADD => {
                let (tag, delta) = (r.u8(), r.u64());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_WORK_ADD request".to_owned());
                }
                let counter = work_counter(tag)
                    .ok_or_else(|| format!("an unknown work counter {tag} in RT_WORK_ADD"))?;
                add(counter, delta);
                Ok(Vec::new())
            }
            op::RT_TASK_BEGIN => {
                let co = coord.ok_or_else(|| {
                    "coordinator-only RT_TASK_BEGIN outside coordinator".to_owned()
                })?;
                let (task_kind, name) = (r.u8(), r.str().to_owned());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_TASK_BEGIN request".to_owned());
                }
                task_meta(task_kind)?;
                *co.own.borrow_mut() =
                    Some(JobCtx::named(task_kind, name, self.host.clock.now_ns()));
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
                    if self.should_stop() {
                        return false;
                    }
                    if let Ok((kind_name, _)) = task_meta(j.task_kind) {
                        self.count_task(kind_name, j.started);
                    }
                    true
                });
                Ok(if ok { vec![1] } else { Vec::new() })
            }
            op::RT_ABORT => {
                let (task_kind, msg) = (r.u8(), r.str().to_owned());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed RT_ABORT request".to_owned());
                }
                let (_, stage) = task_meta(task_kind)?;
                self.record_stop(stage, NotImplemented::bug(stage, msg));
                Ok(Vec::new())
            }
            other => Err(format!("an unknown OP_RUNTIME sub-opcode {other}")),
        }
    }
}

/// Test-only probe sending one raw request `req` to [`DriverHost`].
#[cfg(feature = "testing")]
#[must_use]
pub(crate) fn probe_request<'a>(
    host: &'a Host<'a>,
    req: &[u8],
    with_coord: bool,
    ext: Option<Box<ExtHandler<'a>>>,
) -> (Option<String>, bool) {
    let keep = Arc::new(HostKeep::new(1));
    let driver = DriverHost::new(host, Hash128(1), keep, Vec::new(), Vec::new(), ext);
    let coord = CoordCtx {
        pool: RefCell::new(PoolGuard::new(&driver)),
        scope: None,
        own: RefCell::new(None),
    };
    let mut job = JobCtx::default();
    let _ = driver.serve_or_abort(with_coord.then_some(&coord), &mut job, req);
    let status =
        driver.serve_or_abort(with_coord.then_some(&coord), &mut job, &[op::OP_SRC_STATUS]);
    let bug = lock(&driver.stage_stop)
        .as_ref()
        .map(|(_, stop)| stop.what.clone());
    (bug, !status.is_empty())
}

/// Test-only probe verifying `OP_BLOB_FREE`, `GATHER_BLOB_IF_CHANGED`, and
/// `ClaimGuard` RAII reset on `JobCtx` drop.
#[cfg(feature = "testing")]
pub fn probe_host_primitives(host: &Host<'_>) {
    use hd_base::wire::Writer;

    let keep = Arc::new(HostKeep::new(1));
    let driver = DriverHost::new(
        host,
        Hash128(1),
        Arc::clone(&keep),
        Vec::new(),
        Vec::new(),
        None,
    );
    let mut job = JobCtx::default();

    // 1. OP_BLOB_FREE drops backing Arc.
    let backing: Arc<[u8]> = Arc::from(&b"hello world"[..]);
    let id = keep
        .blobs
        .push(crate::CacheSection::whole(Arc::clone(&backing)));
    assert_eq!(Arc::strong_count(&backing), 2);
    let mut free = Writer::default();
    free.u8(op::OP_BLOB_FREE);
    free.u32(1);
    free.u32(id);
    assert!(driver.serve(None, &mut job, &free.bytes).is_ok());
    assert_eq!(Arc::strong_count(&backing), 1);

    // 2. OP_BLOB_GATHER unchanged vs changed.
    let (old_id, same_id, diff_id) = (
        keep.blobs.push_bytes(b"abcdef"),
        keep.blobs.push_bytes(b"cd"),
        keep.blobs.push_bytes(b"XY"),
    );
    let gather = |piece_id: u32| {
        let mut w = Writer::default();
        w.u8(op::OP_BLOB_GATHER);
        w.u8(op::GATHER_BLOB_IF_CHANGED);
        w.u8(0);
        w.u32(1);
        w.u8(op::PIECE_BLOB_EQ);
        w.u32(piece_id);
        w.u32(old_id);
        w.u32(2);
        w.u32(2);
        w.bytes
    };
    assert_eq!(
        driver.serve(None, &mut job, &gather(same_id)).unwrap(),
        [0; 9]
    );
    let changed = driver.serve(None, &mut job, &gather(diff_id)).unwrap();
    let mut cr = Reader::new(&changed);
    let (new_id, new_len, did_change) = (cr.u32(), cr.u32(), cr.u8());
    assert!(new_id != 0 && new_len == 2 && did_change == 1 && &*keep.blobs.get(new_id) == b"XY");

    // 3. ClaimGuard RAII resets unfinished claim on JobCtx drop.
    let mut claim = Writer::default();
    claim.u8(op::OP_CLAIM);
    claim.u8(7);
    claim.u32(42);
    {
        let mut doomed = JobCtx::default();
        assert_eq!(
            driver.serve(None, &mut doomed, &claim.bytes).unwrap(),
            [op::CLAIM_WON]
        );
    }
    assert_eq!(
        driver.serve(None, &mut job, &claim.bytes).unwrap(),
        [op::CLAIM_WON]
    );
    let mut finish = Writer::default();
    finish.u8(op::OP_CLAIM_FINISH);
    finish.u8(7);
    finish.u32(42);
    finish.blob(b"done");
    assert!(driver.serve(None, &mut job, &finish.bytes).is_ok());
    assert_eq!(
        driver.serve(None, &mut job, &claim.bytes).unwrap(),
        b"\x01done"
    );
}

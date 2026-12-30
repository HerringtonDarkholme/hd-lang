//! Worker pool, zero-copy blob arena, parse/index deduplication, and read-only
//! `SharedBoard` for the front half of a compilation run (#3384).
//!
//! Precedent: rustc's parallel query worker pool with per-worker front stage
//! instances and `selfhost/src/program/coordinator.hd`'s opaque blob arena.
//!
//! Cost: O(1) blob lookups and zero payload copies across Wasm; O(1) array
//! mailbox dispatch per worker; each file parsed and std import index built at
//! most once across all worker threads.

#[cfg(feature = "threads")]
use std::any::Any;
#[cfg(all(feature = "threads", feature = "testing"))]
use std::cell::Cell;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

use hd_base::syntax::columns::File;
use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_base::{Hash128, NotImplemented, Stage};
use hd_project::{SourceEntry, SourceSet};

use super::NO_ROWS;
use super::host::{CoordCtx, FrontState, JobCtx, op};
use crate::{CacheSection, lock, selfhost, u32_of};

pub(super) fn rlock<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn wlock<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(PoisonError::into_inner)
}

/// Zero-copy opaque blob arena (`BlobId` is 1-based; 0 denotes empty).
#[derive(Default)]
pub(crate) struct Blobs(RwLock<Vec<CacheSection>>);

fn empty_section() -> CacheSection {
    static EMPTY: OnceLock<Arc<[u8]>> = OnceLock::new();
    CacheSection::whole(Arc::clone(EMPTY.get_or_init(|| Arc::from(&[][..]))))
}

impl Blobs {
    pub(super) fn push(&self, s: CacheSection) -> u32 {
        if s.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.0);
        g.push(s);
        u32_of(g.len())
    }

    pub(crate) fn push_bytes(&self, b: &[u8]) -> u32 {
        if b.is_empty() {
            0
        } else {
            self.push(CacheSection::whole(Arc::from(b)))
        }
    }

    pub(crate) fn get(&self, id: u32) -> CacheSection {
        if id == 0 {
            return empty_section();
        }
        rlock(&self.0)
            .get(id as usize - 1)
            .cloned()
            .unwrap_or_else(empty_section)
    }

    pub(super) fn split_row(&self, id: u32, off: usize, len: usize) -> Option<Vec<CacheSection>> {
        let whole = self.get(id);
        let (mut r, base, mut out) = (
            Reader::new(whole.get(off..off.checked_add(len)?)?),
            whole.range.start + off,
            Vec::new(),
        );
        while !r.at_end() {
            let (start, n) = (base + r.pos() + 4, r.blob().len());
            if !r.ok() {
                return None;
            }
            out.push(CacheSection {
                bytes: Arc::clone(&whole.bytes),
                range: start..start + n,
            });
        }
        Some(out)
    }

    pub(super) fn pack(&self, ids: &[u32]) -> (u32, u32) {
        let secs: Vec<_> = ids.iter().map(|&id| self.get(id)).collect();
        let mut w = Writer {
            bytes: Vec::with_capacity(secs.iter().map(|s| 4 + s.len()).sum()),
        };
        for s in &secs {
            w.blob(s);
        }
        let len = u32_of(w.bytes.len());
        (self.push(CacheSection::whole(w.bytes.into())), len)
    }
}

/// Registers `sections` zero-copy in `blobs`, writing `(id, len)` and, for bits
/// set in `peek_mask`, `(nonzero, head[..min(len, 32)])`.
pub(crate) fn write_sections(
    w: &mut Writer,
    blobs: &Blobs,
    sections: impl IntoIterator<Item = CacheSection>,
    peek_mask: u16,
) {
    let sections: Vec<_> = sections.into_iter().collect();
    w.len_of(&sections);
    for (i, s) in sections.into_iter().enumerate() {
        let len = u32_of(s.len());
        let head = (i < 16 && ((peek_mask >> i) & 1 != 0))
            .then(|| (s.iter().any(|&b| b != 0), s[..s.len().min(32)].to_vec()));
        w.u32(blobs.push(s));
        w.u32(len);
        if let Some((nz, h)) = head {
            w.u8(u8::from(nz));
            w.blob(&h);
        }
    }
}

/// Deduplicating parse cache shared across coordinator and workers.
#[derive(Default)]
pub(super) enum Parsed {
    #[default]
    Not,
    Running,
    Kept(Result<Arc<File>, NotImplemented>),
}

#[derive(Default)]
pub(super) struct FileParse {
    pub(super) state: Mutex<Parsed>,
    ended: Condvar,
}

pub(super) struct Parsing<'a> {
    file: &'a FileParse,
    pub(super) len: u32,
    ended: bool,
}

impl Parsing<'_> {
    pub(super) fn keep(mut self, res: Result<Arc<File>, NotImplemented>) {
        self.ended = true;
        *lock(&self.file.state) = Parsed::Kept(res);
        self.file.ended.notify_all();
    }
}

impl Drop for Parsing<'_> {
    fn drop(&mut self) {
        if !self.ended {
            *lock(&self.file.state) = Parsed::Not;
            self.file.ended.notify_all();
        }
    }
}

pub(super) struct ParseCache {
    pub(super) parses: Vec<FileParse>,
    pub(super) found: Vec<AtomicBool>,
}

impl ParseCache {
    pub(super) fn new(n: usize) -> Self {
        Self {
            parses: (0..n).map(|_| FileParse::default()).collect(),
            found: (0..n).map(|_| AtomicBool::new(false)).collect(),
        }
    }

    fn settled(&self, m: usize) -> std::sync::MutexGuard<'_, Parsed> {
        self.parses[m]
            .ended
            .wait_while(lock(&self.parses[m].state), |p| {
                matches!(p, Parsed::Running)
            })
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn file(
        &self,
        stages: &selfhost::Session,
        m: usize,
        text: &str,
        path: &str,
    ) -> Result<Arc<File>, NotImplemented> {
        loop {
            if let Parsed::Kept(f) = &*self.settled(m) {
                return f.clone();
            }
            let mut inst = stages.hold()?;
            let mut s = lock(&self.parses[m].state);
            if !matches!(*s, Parsed::Not) {
                continue;
            }
            *s = Parsed::Running;
            drop(s);
            let p = Parsing {
                file: &self.parses[m],
                len: u32_of(text.len()),
                ended: false,
            };
            let f = inst.file(text, path).map(Arc::new);
            p.keep(f.clone());
            return f;
        }
    }

    pub(super) fn source(
        &self,
        m: usize,
        text: &str,
        want: bool,
    ) -> (Option<Parsing<'_>>, Vec<u8>) {
        let mut s = self.settled(m);
        match &*s {
            Parsed::Kept(Ok(f)) => (None, selfhost::parsed(|out| f.write(text, out))),
            Parsed::Not if want => {
                *s = Parsed::Running;
                (
                    Some(Parsing {
                        file: &self.parses[m],
                        len: u32_of(text.len()),
                        ended: false,
                    }),
                    selfhost::source(text, selfhost::Wanted::Yes),
                )
            }
            _ => (None, selfhost::source(text, selfhost::Wanted::No)),
        }
    }
}

/// Deduplicates building std's import index across parallel workers.
#[derive(Default)]
pub(super) struct IndexJob {
    pub(super) building: Mutex<bool>,
    pub(super) ended: Condvar,
}

pub(super) struct BuildingIndex<'a>(pub(super) &'a IndexJob);

impl Drop for BuildingIndex<'_> {
    fn drop(&mut self) {
        *lock(&self.0.building) = false;
        self.0.ended.notify_all();
    }
}

/// Published blob handles for one unit's interface on `SharedBoard`.
pub(super) struct IfaceBlobs {
    pub(super) blob: u32,
    pub(super) anchors: u32,
    pub(super) private: u32,
    pub(super) looped: u32,
    pub(super) broken: u32,
    pub(super) uses: u32,
}

pub(super) struct IfaceEntry {
    pub(super) blobs: IfaceBlobs,
    pub(super) deep: Hash128,
    pub(super) tail: Vec<u8>,
}

/// Published check section handles (`PART_FLOW`, `PART_JOINT`, `PART_BINDINGS`)
/// for one module on `SharedBoard`.
#[derive(Clone, Copy, Default)]
pub(super) struct CheckSlots {
    pub(super) flow: u32,
    pub(super) joint: u32,
    pub(super) bindings: u32,
}

/// Read-only board published by the coordinator for parallel workers and lazy
/// post-front calls.
#[derive(Default)]
pub(super) struct SharedBoard {
    pub(super) project: OnceLock<Vec<u8>>,
    pub(super) ifaces: RwLock<Vec<Option<IfaceEntry>>>,
    pub(super) checks: RwLock<Vec<CheckSlots>>,
    pub(super) loose: Mutex<Vec<u32>>,
    pub(super) settled: Mutex<Vec<u32>>,
    pub(super) has_errors: AtomicBool,
}

impl SharedBoard {
    /// Serves one `OP_WORKER_GET` request; returns `Err` for an unknown
    /// sub-opcode or check-part slot so the host stops the run as a stage bug.
    pub(super) fn worker_get(&self, blobs: &Blobs, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let sub = r.u8();
        match sub {
            op::W_PROJECT => Ok(self.project.get().cloned().unwrap_or_default()),
            op::W_INTERFACE | op::W_ANCHORS => {
                if sub == op::W_INTERFACE {
                    add(Counter::StageInterfaces, 1);
                }
                let g = rlock(&self.ifaces);
                let Some(Some(entry)) = g.get(r.u32() as usize) else {
                    return Ok(Vec::new());
                };
                let b = &entry.blobs;
                let mut w = Writer::default();
                w.blob(&blobs.get(b.blob));
                if sub == op::W_ANCHORS {
                    w.bytes.extend_from_slice(&blobs.get(b.anchors));
                } else {
                    w.bytes.extend_from_slice(&blobs.get(b.private));
                    w.bytes.extend_from_slice(&blobs.get(b.looped));
                    let broken = (b.broken != 0).then(|| blobs.get(b.broken));
                    w.bytes
                        .extend_from_slice(broken.as_deref().unwrap_or(&NO_ROWS));
                    w.bytes.extend_from_slice(&blobs.get(b.uses));
                    w.bytes.extend_from_slice(&entry.tail);
                }
                Ok(w.bytes)
            }
            op::W_DEEP => {
                let g = rlock(&self.ifaces);
                let Some(Some(entry)) = g.get(r.u32() as usize) else {
                    return Ok(vec![0]);
                };
                let mut w = Writer::default();
                w.u8(1);
                w.hash(entry.deep);
                Ok(w.bytes)
            }
            op::W_LOOSE | op::W_SETTLED => {
                let list = if sub == op::W_LOOSE {
                    &self.loose
                } else {
                    &self.settled
                };
                let (g, from) = (lock(list), r.u32() as usize);
                let mut w = Writer::default();
                for &u in &g[from.min(g.len())..] {
                    w.u32(u);
                }
                Ok(w.bytes)
            }
            op::W_CHECK_PART => {
                let (m, slot) = (r.u32() as usize, r.u8());
                let slots = rlock(&self.checks).get(m).copied().unwrap_or_default();
                let id = match slot {
                    op::PART_FLOW => slots.flow,
                    op::PART_JOINT => slots.joint,
                    op::PART_BINDINGS => slots.bindings,
                    other => return Err(format!("check-part slot {other}")),
                };
                Ok(if id == 0 {
                    Vec::new()
                } else {
                    blobs.get(id).to_vec()
                })
            }
            op::W_HAS_ERRORS => Ok(if self.has_errors.load(Ordering::Relaxed) {
                vec![1]
            } else {
                Vec::new()
            }),
            other => Err(format!("sub-opcode {other}")),
        }
    }
}

/// One dispatched job waiting in a worker's mailbox.
#[cfg(feature = "threads")]
pub(super) struct Mail {
    pub(super) key: u32,
    pub(super) name: String,
    pub(super) payload: Vec<u8>,
}

/// Per-worker mailbox state (`jobs` is indexed directly by worker `0..n`).
pub(super) struct Boxes {
    #[cfg(feature = "threads")]
    pub(super) jobs: Vec<Option<Mail>>,
    ended: Vec<(u32, Vec<u8>)>,
    #[cfg(feature = "threads")]
    closed: bool,
    stopped: bool,
    #[cfg(feature = "threads")]
    panic: Option<Box<dyn Any + Send>>,
}

pub(super) struct Board {
    pub(super) boxes: Mutex<Boxes>,
    pub(super) mail: Vec<Condvar>,
    ended: Condvar,
}

impl Board {
    pub(super) fn new(n: usize) -> Self {
        Self {
            boxes: Mutex::new(Boxes {
                #[cfg(feature = "threads")]
                jobs: (0..n).map(|_| None).collect(),
                ended: Vec::new(),
                #[cfg(feature = "threads")]
                closed: false,
                stopped: false,
                #[cfg(feature = "threads")]
                panic: None,
            }),
            mail: (0..n).map(|_| Condvar::new()).collect(),
            ended: Condvar::new(),
        }
    }

    /// Marks the board stopped and wakes any waiting coordinator or worker so
    /// a stage bug ends the run immediately without deadlocking.
    pub(super) fn abort(&self) {
        lock(&self.boxes).stopped = true;
        self.ended.notify_all();
        for c in &self.mail {
            c.notify_one();
        }
    }

    #[cfg(feature = "threads")]
    fn next(&self, w: usize) -> Option<Mail> {
        let mut b = lock(&self.boxes);
        loop {
            if b.closed || b.stopped {
                return None;
            }
            if let Some(job) = b.jobs[w].take() {
                return Some(job);
            }
            b = self.mail[w].wait(b).unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(super) fn wait(&self) -> Vec<u8> {
        let mut b = self
            .ended
            .wait_while(lock(&self.boxes), |b| b.ended.is_empty() && !b.stopped)
            .unwrap_or_else(PoisonError::into_inner);
        let mut w = Writer::default();
        if !b.stopped {
            for (k, ans) in std::mem::take(&mut b.ended) {
                w.u32(k);
                w.blob(&ans);
            }
        }
        w.bytes
    }

    #[cfg(feature = "threads")]
    fn answer(&self, k: u32, ans: Option<Vec<u8>>) {
        let mut b = lock(&self.boxes);
        match ans {
            Some(a) => b.ended.push((k, a)),
            None => b.stopped = true,
        }
        self.ended.notify_one();
    }
}

pub(super) fn kind_of(name: &str) -> (&'static str, Stage) {
    match name.split(' ').next() {
        Some("Parse") => ("Parse", Stage::Parse),
        Some("UnitIface") => ("UnitIface", Stage::UnitIface),
        Some("HeaderCheck") => ("HeaderCheck", Stage::HeaderCheck),
        Some("ModulePrep") => ("ModulePrep", Stage::Body),
        Some("Together") => ("Together", Stage::PackageResult),
        _ => ("UnitGraph", Stage::UnitGraph),
    }
}

fn failed(name: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        kind_of(name).1,
        format!("the front stage failed on the job `{name}`: {why}"),
    )
}

#[cfg(all(feature = "threads", feature = "testing"))]
thread_local! {
    static FRONT_SPAWN_LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Runs `f` while allowing at most `limit` front-stage worker threads to start
/// on the current thread (simulating OS thread-spawn failure in tests).
#[cfg(feature = "testing")]
pub fn with_front_spawn_limit<R>(limit: usize, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "threads")]
    {
        struct Reset(Option<usize>);
        impl Drop for Reset {
            fn drop(&mut self) {
                FRONT_SPAWN_LIMIT.set(self.0);
            }
        }
        let prev = FRONT_SPAWN_LIMIT.replace(Some(limit));
        let _guard = Reset(prev);
        f()
    }
    #[cfg(not(feature = "threads"))]
    {
        let _ = limit;
        f()
    }
}

/// Runs the coordinator with up to `threads` parallel worker threads (or
/// serially in-process when `threads <= 1` or when no worker thread starts).
/// `make_start` receives the actual number of started worker threads (`0` means
/// the coordinator executes jobs itself).
pub(super) fn run_with_pool<'a, 's>(
    state: &'s Arc<FrontState<'a>>,
    looping: Option<&selfhost::Session>,
    sets: &[&'a dyn SourceSet],
    listed: &[Vec<SourceEntry>],
    make_start: impl FnOnce(usize) -> Vec<u8>,
    threads: usize,
) -> Result<Vec<u8>, NotImplemented> {
    let run_coord =
        |board: &Board, start: Vec<u8>, parallel: bool| -> Result<Vec<u8>, NotImplemented> {
            let _span = hd_base::trace::span("phase", || "graph".to_owned());
            let stages = if parallel {
                looping.unwrap_or(&state.keep.stages)
            } else {
                &state.keep.stages
            };
            let mut inst = stages.hold()?;
            let (own, mut rest) = (RefCell::new(None::<JobCtx<'s>>), JobCtx::default());
            let co = CoordCtx {
                board,
                sets,
                listed,
                own: &own,
                parallel,
            };
            let res = hd_cache::task(|| {
                inst.does(
                    start,
                    &mut |req| {
                        let is_lifecycle = matches!(
                            req.first().copied(),
                            Some(op::OP_START_JOB | op::OP_END_JOB)
                        );
                        if is_lifecycle {
                            return state.keep.serve(
                                state.host,
                                state.toolchain,
                                state.texts.get(),
                                Some(state),
                                Some(&co),
                                &mut rest,
                                req,
                                parallel,
                            );
                        }
                        let mut cur = own.borrow_mut();
                        let job = cur.as_mut().unwrap_or(&mut rest);
                        state.keep.serve(
                            state.host,
                            state.toolchain,
                            state.texts.get(),
                            Some(state),
                            Some(&co),
                            job,
                            req,
                            parallel,
                        )
                    },
                    |why| failed(own.borrow().as_ref().map_or("graph", |j| &j.name), why),
                )
            });
            if let Some(mut j) = own.borrow_mut().take()
                && let Some(bug) = j.failed.take()
            {
                lock(&state.stage_stop).get_or_insert((bug.stage, bug));
            }
            if let Some(bug) = rest.failed.take() {
                lock(&state.stage_stop).get_or_insert((bug.stage, bug));
            }
            res
        };
    #[cfg(feature = "threads")]
    if threads > 1 {
        let board = &Board::new(threads);
        let mut res = Err(failed("graph", "did not run"));
        std::thread::scope(|scope| {
            let started = (0..threads)
                .map_while(|w| {
                    #[cfg(feature = "testing")]
                    if FRONT_SPAWN_LIMIT.get().is_some_and(|max| w >= max) {
                        return None;
                    }
                    std::thread::Builder::new()
                        .name(format!("hd-front-{w}"))
                        .stack_size(crate::sched::pool::WORKER_STACK)
                        .spawn_scoped(scope, move || worker_loop(state, board, w))
                        .ok()
                })
                .count();
            lock(&board.boxes).jobs.truncate(started);
            let parallel = started > 0;
            let start = make_start(started);
            res = run_coord(board, start, parallel);
            lock(&board.boxes).closed = true;
            board.mail.iter().for_each(Condvar::notify_one);
        });
        if let Some(p) = lock(&board.boxes).panic.take() {
            std::panic::resume_unwind(p);
        }
        return res;
    }
    let _ = threads;
    run_coord(&Board::new(0), make_start(0), false)
}

#[cfg(feature = "threads")]
fn worker_loop(state: &FrontState<'_>, board: &Board, worker: usize) {
    let run = std::panic::AssertUnwindSafe(|| {
        let mut inst = None;
        while let Some(mail) = board.next(worker) {
            let Mail {
                key: k,
                name,
                payload: line,
            } = mail;
            if inst.is_none() {
                match state.keep.stages.hold() {
                    Ok(h) => inst = Some(h),
                    Err(e) => {
                        lock(&state.stage_stop).get_or_insert((Stage::UnitGraph, e));
                        board.answer(k, None);
                        return;
                    }
                }
            }
            let ans = inst.as_mut().and_then(|held| {
                hd_cache::task(|| {
                    if line.starts_with(b"iface ") {
                        add(Counter::StageIfaces, 1);
                    }
                    let mut job = JobCtx::named(name.clone(), state.host.clock.now_ns());
                    let res = held.does(
                        line,
                        &mut |req| {
                            state.keep.serve(
                                state.host,
                                state.toolchain,
                                state.texts.get(),
                                Some(state),
                                None,
                                &mut job,
                                req,
                                true,
                            )
                        },
                        |why| failed(&name, why),
                    );
                    let res = match res {
                        Ok(b) => Some(b),
                        Err(e) => {
                            lock(&state.stage_stop).get_or_insert((kind_of(&name).1, e));
                            None
                        }
                    };
                    if let Some(bug) = job.failed.take() {
                        lock(&state.stage_stop).get_or_insert((bug.stage, bug));
                        return None;
                    }
                    if state.should_stop() {
                        return None;
                    }
                    state.count_task(kind_of(&job.name).0, job.started);
                    res
                })
            });
            board.answer(k, ans);
        }
    });
    if let Err(p) = std::panic::catch_unwind(run) {
        lock(&board.boxes).panic.get_or_insert(p);
        board.answer(0, None);
    }
}

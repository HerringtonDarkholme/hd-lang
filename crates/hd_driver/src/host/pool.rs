//! Parallel stage fan-out (`OP_PAR_MAP`), worker-side `JobSpec` hole splicing,
//! and persistent affinity worker pool (`OP_POOL_START`, `OP_POOL_SEND`,
//! `OP_POOL_WAIT`, `OP_POOL_END`) for [`super::DriverHost`].
//!
//! `OP_PAR_MAP` fans out N opaque [`JobSpec`] payloads across a configured
//! stage slot via `sched::par_map`, splicing blob holes and allocating
//! `RESULT_BLOBS` `Arc`s on worker threads with zero locks held during stage
//! execution. `OP_POOL_*` keeps one lock + one per-worker condvar wakeup per
//! job and holds each worker's stage instance warm inside `std::thread::scope`
//! with zero `unsafe`; dropping [`PoolGuard`] signals shutdown and wakes all
//! workers so an abort never hangs.

use std::sync::Arc;

use hd_base::NotImplemented;
use hd_base::wire::{Reader, Writer};

use super::blobs::BlobArena;
use super::{CoordCtx, DriverHost, JobCtx, MAX_STAGE_DEPTH, RunScope, op};
use crate::{CacheSection, Executor, u32_of};

/// One blob slice spliced into a [`JobSpec`] base buffer at byte offset `at`.
#[derive(Clone, Copy)]
pub(crate) struct BlobHole {
    at: u32,
    blob_id: u32,
    off: u32,
    len: u32,
}

/// Borrowed job payload specification for `OP_STAGE_CALL` and `OP_PAR_MAP`.
pub(crate) enum JobSpec<'a> {
    Raw(&'a [u8]),
    Blob(u32),
    Holes {
        base: &'a [u8],
        holes: Vec<BlobHole>,
    },
}

/// Owned job payload specification queued to a persistent worker in `OP_POOL_SEND`.
#[cfg(feature = "threads")]
pub(crate) enum JobSpecOwned {
    Raw(Vec<u8>),
    Blob(u32),
    Holes { base: Vec<u8>, holes: Vec<BlobHole> },
}

/// Parses one [`JobSpec`] from `r` (`JOB_RAW`, `JOB_BLOB`, or `JOB_HOLES`).
pub(crate) fn read_job_spec<'a>(r: &mut Reader<'a>) -> Result<JobSpec<'a>, String> {
    match r.u8() {
        op::JOB_RAW => Ok(JobSpec::Raw(r.blob())),
        op::JOB_BLOB => Ok(JobSpec::Blob(r.u32())),
        op::JOB_HOLES => {
            let base = r.blob();
            let holes = (0..r.count())
                .map(|_| BlobHole {
                    at: r.u32(),
                    blob_id: r.u32(),
                    off: r.u32(),
                    len: r.u32(),
                })
                .collect();
            Ok(JobSpec::Holes { base, holes })
        }
        other => Err(format!("an unknown JobSpec tag {other}")),
    }
}

/// Splices `holes` from `blobs` into `base` on the calling thread, acquiring
/// `blobs`'s read lock only long enough to clone `Blob` handles.
fn splice_holes(base: &[u8], holes: &[BlobHole], blobs: &BlobArena) -> Result<Vec<u8>, String> {
    if holes.is_empty() {
        return Ok(base.to_vec());
    }
    let ids: Vec<u32> = holes.iter().map(|h| h.blob_id).collect();
    let held = blobs.get_many(&ids)?;
    let mut prev_at: usize = 0;
    let mut total: usize = base.len();
    let mut slices: Vec<(usize, &[u8], bool)> = Vec::with_capacity(holes.len());
    for (h, blob) in holes.iter().zip(&held) {
        let at = h.at as usize;
        if at < prev_at || at > base.len() {
            return Err(format!("invalid hole offset {at} in JobSpec"));
        }
        prev_at = at;
        let bytes = blob.as_bytes();
        let off = h.off as usize;
        let (slice, prefixed) = match h.len {
            op::READ_ALL => (bytes.get(off..), false),
            op::READ_LEN_PREFIXED => (bytes.get(off..), true),
            n => (
                off.checked_add(n as usize)
                    .and_then(|end| bytes.get(off..end)),
                false,
            ),
        };
        let slice = slice.ok_or_else(|| {
            format!(
                "out-of-range hole slice {off}..+{} for blob {} in JobSpec",
                h.len, h.blob_id
            )
        })?;
        total = total
            .checked_add(slice.len() + usize::from(prefixed) * 4)
            .ok_or_else(|| "JobSpec spliced payload size overflow".to_owned())?;
        slices.push((at, slice, prefixed));
    }
    let mut out = Vec::with_capacity(total);
    let mut done: usize = 0;
    for (at, slice, prefixed) in slices {
        out.extend_from_slice(&base[done..at]);
        if prefixed {
            out.extend_from_slice(&u32_of(slice.len()).to_le_bytes());
        }
        out.extend_from_slice(slice);
        done = at;
    }
    out.extend_from_slice(&base[done..]);
    Ok(out)
}

impl JobSpec<'_> {
    pub(crate) fn materialize(&self, blobs: &BlobArena) -> Result<Vec<u8>, String> {
        match self {
            Self::Raw(bytes) => Ok(bytes.to_vec()),
            Self::Blob(id) => Ok(blobs.get(*id)?.as_bytes().to_vec()),
            Self::Holes { base, holes } => splice_holes(base, holes, blobs),
        }
    }

    #[cfg(feature = "threads")]
    pub(crate) fn into_owned(self) -> JobSpecOwned {
        match self {
            Self::Raw(b) => JobSpecOwned::Raw(b.to_vec()),
            Self::Blob(id) => JobSpecOwned::Blob(id),
            Self::Holes { base, holes } => JobSpecOwned::Holes {
                base: base.to_vec(),
                holes,
            },
        }
    }
}

#[cfg(feature = "threads")]
impl JobSpecOwned {
    pub(crate) fn materialize(self, blobs: &BlobArena) -> Result<Vec<u8>, String> {
        match self {
            Self::Raw(bytes) => Ok(bytes),
            Self::Blob(id) => Ok(blobs.get(id)?.as_bytes().to_vec()),
            Self::Holes { base, holes } => splice_holes(&base, &holes, blobs),
        }
    }
}

#[cfg(all(feature = "threads", feature = "testing"))]
thread_local! {
    static FRONT_SPAWN_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` while allowing at most `limit` worker threads to start on the
/// current thread (simulating OS thread-spawn failure in tests).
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
        let _guard = Reset(FRONT_SPAWN_LIMIT.replace(Some(limit)));
        f()
    }
    #[cfg(not(feature = "threads"))]
    {
        let _ = limit;
        f()
    }
}

fn par_items<T: Sync, R: Send>(
    executor: Executor,
    items: &[T],
    f: impl Fn(&T) -> R + Sync + Send,
) -> Vec<R> {
    #[cfg(feature = "threads")]
    if let Executor::Pool(threads) = executor
        && items.len() > 1
    {
        if crate::sched::map_width() > 1 {
            return crate::sched::par_map(items, &f);
        }
        return crate::sched::pool::run(threads, |_| crate::sched::par_map(items, &f));
    }
    let _ = executor;
    items.iter().map(f).collect()
}

/// Serves `OP_PAR_MAP`: `[slot: u8, result_mode: u8, count: u32, JobSpec*]`.
/// Fans out jobs across `slot`'s stage instances, splicing `JobSpec` holes on
/// worker threads and returning either inline blobs (`RESULT_BYTES`) or
/// `BlobArena` handles (`RESULT_BLOBS`, allocating `Arc`s on worker threads).
pub(crate) fn op_par_map<'s, 'a>(
    driver: &'s DriverHost<'a>,
    coord: &CoordCtx<'s, 'a, '_>,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    let (slot, result_mode) = (r.u8(), r.u8());
    if result_mode & !(op::RESULT_BLOBS | op::PAR_COORD) != 0 {
        return Err(format!("an unknown OP_PAR_MAP result mode {result_mode}"));
    }
    let result_blobs = result_mode & op::RESULT_BLOBS != 0;
    let par_coord = result_mode & op::PAR_COORD != 0;
    if par_coord && coord.depth >= MAX_STAGE_DEPTH {
        return Err(format!(
            "OP_STAGE_CALL nesting depth limit ({MAX_STAGE_DEPTH}) exceeded"
        ));
    }
    let count = r.count();
    let mut specs = Vec::with_capacity(count);
    for _ in 0..count {
        specs.push(read_job_spec(r)?);
    }
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_PAR_MAP request".to_owned());
    }
    let session = driver.keep.slot_session(slot)?;
    let run_scope = coord.current_scope();
    let stage_label = session.label();
    let default_stage = (driver.stage_of)("");
    let next_depth = coord.depth + 1;
    let run_one = |spec: &JobSpec<'_>| -> Option<Vec<u8>> {
        if driver.should_stop() {
            return None;
        }
        let payload = match spec.materialize(&driver.keep.blobs) {
            Ok(p) => p,
            Err(why) => {
                driver.record_stop(
                    default_stage,
                    NotImplemented::bug(
                        default_stage,
                        format!("the {stage_label} stage sent {why}"),
                    ),
                );
                return None;
            }
        };
        if par_coord {
            return match driver.run_coord_nested(
                &session,
                Arc::clone(&run_scope),
                next_depth,
                false,
                payload,
            ) {
                Ok(b) if !driver.should_stop() => Some(b),
                Ok(_) => None,
                Err(e) => {
                    driver.record_stop(e.stage, e);
                    None
                }
            };
        }
        let mut held = match session.hold() {
            Ok(h) => h,
            Err(e) => {
                driver.record_stop(default_stage, e);
                return None;
            }
        };
        let mut job = JobCtx::with_scope(Arc::clone(&run_scope), next_depth);
        driver.run_stage_job(
            &mut held,
            &mut job,
            payload,
            default_stage,
            "a parallel job",
            stage_label,
        )
    };

    if result_blobs {
        let built: Vec<Option<(Option<CacheSection>, u32)>> =
            par_items(driver.host.executor, &specs, |spec| {
                let bytes = run_one(spec)?;
                let len = u32_of(bytes.len());
                // Allocate Arc on the worker thread BEFORE locking `BlobArena`.
                let sec = (!bytes.is_empty()).then(|| CacheSection::whole(Arc::from(bytes)));
                Some((sec, len))
            });
        if driver.should_stop() || built.iter().any(Option::is_none) {
            return Ok(vec![0]);
        }
        let mut sections = Vec::with_capacity(built.len());
        let mut lens = Vec::with_capacity(built.len());
        for (sec, len) in built.into_iter().flatten() {
            sections.push(sec);
            lens.push(len);
        }
        let ids = run_scope.push_many_blobs(sections);
        let mut w = Writer {
            bytes: Vec::with_capacity(5 + ids.len() * 8),
        };
        w.u8(1);
        w.len_of(&ids);
        for (id, len) in ids.into_iter().zip(lens) {
            w.u32(id);
            w.u32(len);
        }
        return Ok(w.bytes);
    }

    let results: Vec<Option<Vec<u8>>> = par_items(driver.host.executor, &specs, run_one);
    if driver.should_stop() || results.iter().any(Option::is_none) {
        return Ok(vec![0]);
    }
    let cap: usize = 5 + results
        .iter()
        .map(|a| 4 + a.as_ref().map_or(0, Vec::len))
        .sum::<usize>();
    let mut w = Writer {
        bytes: Vec::with_capacity(cap),
    };
    w.u8(1);
    w.len_of(&results);
    for ans in results {
        w.blob(&ans.unwrap_or_default());
    }
    Ok(w.bytes)
}

#[cfg(feature = "threads")]
mod threaded {
    use std::any::Any;
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::thread::{Scope, ScopedJoinHandle};

    use hd_base::NotImplemented;
    use hd_base::wire::{Reader, Writer};

    use super::{DriverHost, JobCtx, JobSpecOwned, RunScope, read_job_spec};
    use crate::{lock, selfhost, u32_of};

    struct Mail {
        key: u32,
        task_kind: String,
        name: String,
        spec: JobSpecOwned,
    }

    struct Boxes {
        jobs: Vec<Option<Mail>>,
        ended: Vec<(u32, Vec<u8>)>,
        closed: bool,
        stopped: bool,
        panic: Option<Box<dyn Any + Send>>,
    }

    /// Shared affinity mailbox board between coordinator and persistent workers.
    pub(crate) struct PoolBoard {
        boxes: Mutex<Boxes>,
        mail: Vec<Condvar>,
        ended: Condvar,
    }

    impl PoolBoard {
        fn new(n: usize) -> Self {
            Self {
                boxes: Mutex::new(Boxes {
                    jobs: (0..n).map(|_| None).collect(),
                    ended: Vec::new(),
                    closed: false,
                    stopped: false,
                    panic: None,
                }),
                mail: (0..n).map(|_| Condvar::new()).collect(),
                ended: Condvar::new(),
            }
        }

        pub(crate) fn abort(&self) {
            lock(&self.boxes).stopped = true;
            self.ended.notify_all();
            for c in &self.mail {
                c.notify_one();
            }
        }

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

        fn wait(&self) -> Vec<u8> {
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

        fn answer(&self, k: u32, ans: Option<Vec<u8>>) {
            let mut b = lock(&self.boxes);
            match ans {
                Some(a) => b.ended.push((k, a)),
                None => b.stopped = true,
            }
            self.ended.notify_one();
        }
    }

    /// Active persistent worker pool owned by the coordinator frame inside
    /// `std::thread::scope`.
    pub(crate) struct PoolGuard<'s, 'a, 'scope> {
        driver: &'s DriverHost<'a>,
        board: Option<Arc<PoolBoard>>,
        handles: Vec<ScopedJoinHandle<'scope, ()>>,
    }

    impl<'s, 'a, 'scope> PoolGuard<'s, 'a, 'scope> {
        pub(crate) fn new(driver: &'s DriverHost<'a>) -> Self {
            Self {
                driver,
                board: None,
                handles: Vec::new(),
            }
        }

        pub(crate) fn is_active(&self) -> bool {
            self.board.is_some()
        }

        pub(crate) fn op_start(
            &mut self,
            scope: Option<&'scope Scope<'scope, 's>>,
            run_scope: &Arc<RunScope<'a>>,
            depth: u8,
            r: &mut Reader<'_>,
        ) -> Result<Vec<u8>, String> {
            let (slot, requested) = (r.u8(), r.u32() as usize);
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_START request".to_owned());
            }
            if self.board.is_some() {
                return Err("OP_POOL_START called while a pool is already active".to_owned());
            }
            let session = self.driver.keep.slot_session(slot)?;
            let want = requested.min(self.driver.host.executor.threads());
            let started = if want > 1
                && let Some(scope) = scope
            {
                let board = Arc::new(PoolBoard::new(want));
                let mut handles = Vec::with_capacity(want);
                for w in 0..want {
                    #[cfg(feature = "testing")]
                    if super::FRONT_SPAWN_LIMIT.get().is_some_and(|lim| w >= lim) {
                        break;
                    }
                    let (d, b, s, rs) = (
                        self.driver,
                        Arc::clone(&board),
                        Arc::clone(&session),
                        Arc::clone(run_scope),
                    );
                    match std::thread::Builder::new()
                        .name(format!("hd-worker-{w}"))
                        .stack_size(crate::sched::pool::WORKER_STACK)
                        .spawn_scoped(scope, move || worker_loop(d, &b, &s, &rs, w, depth))
                    {
                        Ok(h) => handles.push(h),
                        Err(_) => break,
                    }
                }
                let n = handles.len();
                lock(&board.boxes).jobs.truncate(n);
                if n > 0 {
                    *lock(&self.driver.active_pool) = Some(Arc::clone(&board));
                    self.board = Some(board);
                    self.handles = handles;
                }
                n
            } else {
                0
            };
            let mut w = Writer::default();
            w.u32(u32_of(started));
            Ok(w.bytes)
        }

        pub(crate) fn op_send(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            let (w, key, task_kind, name) = (
                r.u32() as usize,
                r.u32(),
                r.str().to_owned(),
                r.str().to_owned(),
            );
            let spec = read_job_spec(r)?.into_owned();
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_SEND request".to_owned());
            }
            if task_kind.is_empty() {
                return Err("an empty task kind in OP_POOL_SEND".to_owned());
            }
            let Some(board) = &self.board else {
                return Err(format!("an out-of-range worker index {w} in OP_POOL_SEND"));
            };
            let mut boxes = lock(&board.boxes);
            let Some(slot) = boxes.jobs.get_mut(w) else {
                return Err(format!("an out-of-range worker index {w} in OP_POOL_SEND"));
            };
            *slot = Some(Mail {
                key,
                task_kind,
                name,
                spec,
            });
            drop(boxes);
            board.mail[w].notify_one();
            Ok(Vec::new())
        }

        pub(crate) fn op_wait(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            if !r.at_end() {
                return Err("a malformed OP_POOL_WAIT request".to_owned());
            }
            Ok(self.board.as_ref().map_or_else(Vec::new, |b| b.wait()))
        }

        pub(crate) fn op_end(&mut self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            if !r.at_end() {
                return Err("a malformed OP_POOL_END request".to_owned());
            }
            self.shutdown(true);
            Ok(Vec::new())
        }

        pub(crate) fn finish(mut self) {
            self.shutdown(true);
        }

        fn shutdown(&mut self, propagate_panic: bool) {
            let Some(board) = self.board.take() else {
                return;
            };
            *lock(&self.driver.active_pool) = None;
            lock(&board.boxes).closed = true;
            for c in &board.mail {
                c.notify_one();
            }
            for h in self.handles.drain(..) {
                let _ = h.join();
            }
            if propagate_panic
                && !std::thread::panicking()
                && let Some(p) = lock(&board.boxes).panic.take()
            {
                std::panic::resume_unwind(p);
            }
        }
    }

    impl Drop for PoolGuard<'_, '_, '_> {
        fn drop(&mut self) {
            self.shutdown(false);
        }
    }

    fn worker_loop<'a>(
        driver: &DriverHost<'a>,
        board: &PoolBoard,
        session: &selfhost::Session,
        run_scope: &Arc<RunScope<'a>>,
        worker: usize,
        depth: u8,
    ) {
        let run = std::panic::AssertUnwindSafe(|| {
            let mut inst = None;
            let stage_label = session.label();
            let default_stage = (driver.stage_of)("");
            while let Some(mail) = board.next(worker) {
                let stage = (driver.stage_of)(&mail.task_kind);
                let payload = match mail.spec.materialize(&driver.keep.blobs) {
                    Ok(p) => p,
                    Err(why) => {
                        driver.record_stop(
                            stage,
                            NotImplemented::bug(
                                stage,
                                format!("the {stage_label} stage sent {why}"),
                            ),
                        );
                        board.answer(mail.key, None);
                        return;
                    }
                };
                if inst.is_none() {
                    match session.hold() {
                        Ok(h) => inst = Some(h),
                        Err(e) => {
                            driver.record_stop(default_stage, e);
                            board.answer(mail.key, None);
                            return;
                        }
                    }
                }
                let ans = inst.as_mut().and_then(|held| {
                    let started = driver.host.clock.now_ns();
                    let mut job = JobCtx::named(
                        Arc::clone(run_scope),
                        mail.task_kind.clone(),
                        mail.name.clone(),
                        started,
                        depth,
                    );
                    let res = driver.run_stage_job(
                        held,
                        &mut job,
                        payload,
                        stage,
                        &format!("the job `{}`", mail.name),
                        stage_label,
                    );
                    if res.is_some() {
                        driver.count_task(&mail.task_kind, started);
                    }
                    res
                });
                board.answer(mail.key, ans);
            }
        });
        if let Err(p) = std::panic::catch_unwind(run) {
            lock(&board.boxes).panic.get_or_insert(p);
            board.answer(0, None);
        }
    }
}

#[cfg(not(feature = "threads"))]
mod serial {
    use std::marker::PhantomData;
    use std::sync::Arc;

    use hd_base::wire::{Reader, Writer};

    use super::{DriverHost, RunScope, read_job_spec};

    pub(crate) struct PoolBoard;
    impl PoolBoard {
        #[allow(clippy::unused_self)]
        pub(crate) fn abort(&self) {}
    }

    pub(crate) struct PoolGuard<'s, 'a, 'scope> {
        driver: &'s DriverHost<'a>,
        _scope: PhantomData<&'scope ()>,
    }

    impl<'s, 'a, 'scope> PoolGuard<'s, 'a, 'scope> {
        pub(crate) fn new(driver: &'s DriverHost<'a>) -> Self {
            Self {
                driver,
                _scope: PhantomData,
            }
        }

        #[allow(clippy::unused_self)]
        pub(crate) fn is_active(&self) -> bool {
            false
        }

        pub(crate) fn op_start(
            &mut self,
            _: Option<&'scope ()>,
            _run_scope: &Arc<RunScope<'a>>,
            _depth: u8,
            r: &mut Reader<'_>,
        ) -> Result<Vec<u8>, String> {
            let (slot, _) = (r.u8(), r.u32());
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_START request".to_owned());
            }
            let _ = self.driver.keep.slot_session(slot)?;
            let mut w = Writer::default();
            w.u32(0);
            Ok(w.bytes)
        }

        #[allow(clippy::unused_self)]
        pub(crate) fn op_send(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            let (w, _, kind, _) = (r.u32(), r.u32(), r.str(), r.str());
            let _ = read_job_spec(r)?;
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_SEND request".to_owned());
            }
            if kind.is_empty() {
                return Err("an empty task kind in OP_POOL_SEND".to_owned());
            }
            Err(format!("an out-of-range worker index {w} in OP_POOL_SEND"))
        }

        #[allow(clippy::unused_self)]
        pub(crate) fn op_wait(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            if !r.at_end() {
                return Err("a malformed OP_POOL_WAIT request".to_owned());
            }
            Ok(Vec::new())
        }

        #[allow(clippy::unused_self)]
        pub(crate) fn op_end(&mut self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            if !r.at_end() {
                return Err("a malformed OP_POOL_END request".to_owned());
            }
            Ok(Vec::new())
        }
    }
}

#[cfg(not(feature = "threads"))]
pub(crate) use serial::{PoolBoard, PoolGuard};
#[cfg(feature = "threads")]
pub(crate) use threaded::{PoolBoard, PoolGuard};

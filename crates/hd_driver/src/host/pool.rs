//! Parallel stage fan-out (`OP_PAR_MAP`) and persistent affinity worker pool
//! (`OP_POOL_START`, `OP_POOL_SEND`, `OP_POOL_WAIT`, `OP_POOL_END`) for
//! [`super::DriverHost`].
//!
//! `OP_PAR_MAP` fans out N opaque job payloads via `sched::par_map`. `OP_POOL_*`
//! keeps one lock + one per-worker condvar wakeup per job and holds each worker's
//! stage instance warm inside `std::thread::scope` with zero `unsafe`; dropping
//! [`PoolGuard`] signals shutdown and wakes all workers so an abort never hangs.

use hd_base::wire::{Reader, Writer};

use super::{DriverHost, JobCtx};
use crate::Executor;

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

/// Serves `OP_PAR_MAP`: runs `count` opaque job payloads across stage instances
/// and returns `[ok: u8, (count: u32, ans*)?]`.
pub(crate) fn op_par_map(driver: &DriverHost<'_>, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let jobs: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_PAR_MAP request".to_owned());
    }
    let default_stage = (driver.stage_of)("");
    let results: Vec<Option<Vec<u8>>> = par_items(driver.host.executor, &jobs, |payload| {
        if driver.should_stop() {
            return None;
        }
        let mut held = match driver.keep.stages.hold() {
            Ok(h) => h,
            Err(e) => {
                driver.record_stop(default_stage, e);
                return None;
            }
        };
        let mut job = JobCtx::default();
        driver.run_stage_job(
            &mut held,
            &mut job,
            payload.to_vec(),
            default_stage,
            "a parallel job",
        )
    });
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

    use hd_base::wire::{Reader, Writer};

    use super::{DriverHost, JobCtx};
    use crate::{lock, u32_of};

    struct Mail {
        key: u32,
        task_kind: String,
        name: String,
        payload: Vec<u8>,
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

        pub(crate) fn op_start(
            &mut self,
            scope: Option<&'scope Scope<'scope, 's>>,
            r: &mut Reader<'_>,
        ) -> Result<Vec<u8>, String> {
            let requested = r.u32() as usize;
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_START request".to_owned());
            }
            if self.board.is_some() {
                return Err("OP_POOL_START called while a pool is already active".to_owned());
            }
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
                    let (d, b) = (self.driver, Arc::clone(&board));
                    match std::thread::Builder::new()
                        .name(format!("hd-worker-{w}"))
                        .stack_size(crate::sched::pool::WORKER_STACK)
                        .spawn_scoped(scope, move || worker_loop(d, &b, w))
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
            let (w, key, task_kind, name, payload) = (
                r.u32() as usize,
                r.u32(),
                r.str().to_owned(),
                r.str().to_owned(),
                r.blob().to_vec(),
            );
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
                payload,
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

    fn worker_loop(driver: &DriverHost<'_>, board: &PoolBoard, worker: usize) {
        let run = std::panic::AssertUnwindSafe(|| {
            let mut inst = None;
            let default_stage = (driver.stage_of)("");
            while let Some(mail) = board.next(worker) {
                let stage = (driver.stage_of)(&mail.task_kind);
                if inst.is_none() {
                    match driver.keep.stages.hold() {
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
                    let mut job = JobCtx::named(mail.task_kind.clone(), mail.name.clone(), started);
                    let res = driver.run_stage_job(
                        held,
                        &mut job,
                        mail.payload,
                        stage,
                        &format!("the job `{}`", mail.name),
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

    use hd_base::wire::{Reader, Writer};

    use super::DriverHost;

    pub(crate) struct PoolBoard;
    impl PoolBoard {
        pub(crate) fn abort(&self) {}
    }

    pub(crate) struct PoolGuard<'s, 'a, 'scope>(PhantomData<(&'s DriverHost<'a>, &'scope ())>);

    impl<'s, 'a, 'scope> PoolGuard<'s, 'a, 'scope> {
        pub(crate) fn new(_: &'s DriverHost<'a>) -> Self {
            Self(PhantomData)
        }

        pub(crate) fn op_start(
            &mut self,
            _: Option<&'scope ()>,
            r: &mut Reader<'_>,
        ) -> Result<Vec<u8>, String> {
            let _ = r.u32();
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_START request".to_owned());
            }
            let mut w = Writer::default();
            w.u32(0);
            Ok(w.bytes)
        }

        pub(crate) fn op_send(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            let (w, _, kind, _, _) = (r.u32(), r.u32(), r.str(), r.str(), r.blob());
            if !r.ok() || !r.at_end() {
                return Err("a malformed OP_POOL_SEND request".to_owned());
            }
            if kind.is_empty() {
                return Err("an empty task kind in OP_POOL_SEND".to_owned());
            }
            Err(format!("an out-of-range worker index {w} in OP_POOL_SEND"))
        }

        pub(crate) fn op_wait(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
            if !r.at_end() {
                return Err("a malformed OP_POOL_WAIT request".to_owned());
            }
            Ok(Vec::new())
        }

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

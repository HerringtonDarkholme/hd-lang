//! The threads of a run (§6.2), feature `threads`: one that does the run, or
//! one for each job of [`run_pool`], and the workers of their batched maps.
//!
//! A batched map ([`crate::sched::par_map`]) runs on the run's rayon pool, which a
//! thread enters from outside: it sleeps until the map is done and runs
//! nothing else meanwhile. So each job starts at the bottom of a thread's
//! stack, and each map item at the bottom of a map worker's, whatever the
//! other threads do (#2423). A rayon worker that waits in a `join` runs any
//! queued job on top of its own frames, as deep as the machine is busy.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

thread_local! {
    static CALLER_RUN: Cell<bool> = const { Cell::new(false) };
    /// The map pool of the run whose graph thread this is.
    static MAPS: RefCell<Option<Arc<Maps>>> = const { RefCell::new(None) };
    /// Whether this thread is a map pool's worker.
    static MAP_WORKER: Cell<bool> = const { Cell::new(false) };
    /// A map worker's pool width.
    static MAP_WIDTH: Cell<usize> = const { Cell::new(1) };
}

/// The width of the map pool this thread maps on or works for; 1 on any
/// other thread.
pub(crate) fn width() -> usize {
    if MAP_WORKER.get() {
        return MAP_WIDTH.get();
    }
    maps().map_or(1, |m| m.pool().current_num_threads())
}

#[cfg(test)]
pub(crate) fn on_caller() -> bool {
    CALLER_RUN.get()
}

/// The map pool a batched map on this thread runs on: the run's, on a
/// graph thread outside a nested graph; none on any other thread.
pub(crate) fn maps() -> Option<Arc<Maps>> {
    if CALLER_RUN.get() {
        return None;
    }
    MAPS.with_borrow(Clone::clone)
}

/// A run's map pool and its turns. The run may keep as many threads busy
/// as it has graph threads: a graph thread running a task takes one turn,
/// and a task's map borrows the turns of idle graph threads (`spare`) for
/// its workers, and gives them back when it ends. A map with none to
/// borrow runs as one job on one worker while its task's thread waits, so
/// it still starts at the bottom of a worker's stack (#2423). So when the
/// graph keeps every graph thread busy, as in a cold build of `lib/std`,
/// maps add no busy threads, and a single task (Collect, Link) maps on all
/// of them. Two
/// thread sets of `threads` each ran 2N threads on N turns: each wakeup,
/// spin and preemption cost CPU time and no wall time (#2628).
pub(crate) struct Maps {
    pool: rayon::ThreadPool,
    /// Turns no task holds or lends: below zero while a task readied after
    /// a map borrowed them runs.
    spare: AtomicIsize,
}

impl Maps {
    pub(crate) fn pool(&self) -> &rayon::ThreadPool {
        &self.pool
    }

    /// Turns a map could borrow now.
    pub(crate) fn spare(&self) -> usize {
        usize::try_from(self.spare.load(Ordering::Relaxed)).unwrap_or(0)
    }

    /// Borrows up to `want` spare turns until the lease drops.
    pub(crate) fn lease(&self, want: usize) -> Lease<'_> {
        let mut now = self.spare.load(Ordering::Relaxed);
        loop {
            let n = usize::try_from(now).unwrap_or(0).min(want);
            if n == 0 {
                return Lease { maps: self, n: 0 };
            }
            let next = now - isize::try_from(n).expect("turns");
            match self
                .spare
                .compare_exchange_weak(now, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Lease { maps: self, n },
                Err(seen) => now = seen,
            }
        }
    }

    fn take(&self, turns: isize) {
        self.spare.fetch_add(turns, Ordering::Relaxed);
    }
}

/// Spare turns a map borrowed; dropping it gives them back.
pub(crate) struct Lease<'a> {
    maps: &'a Maps,
    pub(crate) n: usize,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.maps.take(isize::try_from(self.n).expect("turns"));
    }
}

struct CallerRun(bool);

impl Drop for CallerRun {
    fn drop(&mut self) {
        CALLER_RUN.set(self.0);
    }
}

fn lock<T>(g: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    g.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a job waits for of an earlier one, by its number.
#[derive(Clone, Copy, Debug)]
pub enum After {
    /// It said that others may start.
    Ready(usize),
    /// It ended.
    Done(usize),
}

struct Job {
    waits: u32,
    /// The jobs that wait until it is ready, and until it ended.
    held: [Vec<usize>; 2],
}

/// Jobs that wait for earlier ones, numbered in the order they were added. So
/// that order is one they can run in, and none waits for ever.
#[derive(Default)]
pub struct Jobs(Vec<Job>);

impl Jobs {
    pub fn add(&mut self, after: &[After]) -> usize {
        let at = self.0.len();
        for on in after {
            match *on {
                After::Ready(k) => self.0[k].held[0].push(at),
                After::Done(k) => self.0[k].held[1].push(at),
            }
        }
        self.0.push(Job {
            waits: u32::try_from(after.len()).expect("fewer than 2^32 jobs"),
            held: [Vec::new(), Vec::new()],
        });
        at
    }
}

/// Does a job, by its number. It calls what it is given when the jobs that
/// wait until it is ready may start; its end says so too.
pub type Exec<'a> = dyn Fn(usize, &dyn Fn()) + Sync + 'a;

/// The run's shared state: its jobs, those that wait for nothing, how many
/// run, and the first panic, which stops the run and resumes on the caller.
struct Run {
    jobs: Vec<Job>,
    ready: BinaryHeap<Reverse<usize>>,
    running: usize,
    failed: Option<Box<dyn Any + Send>>,
    /// The jobs made ready and started, and the waits that ended.
    work: usize,
}

impl Run {
    /// Ends the waits for `k` that end when it is ready, and when it ended if
    /// `done`: how many jobs may start now.
    fn told(&mut self, k: usize, done: bool) -> usize {
        let before = self.ready.len();
        for until in 0..=usize::from(done) {
            // A second call finds nothing.
            let held = std::mem::take(&mut self.jobs[k].held[until]);
            self.work += held.len();
            for at in held {
                self.jobs[at].waits -= 1;
                if self.jobs[at].waits == 0 {
                    self.ready.push(Reverse(at));
                }
            }
        }
        self.ready.len() - before
    }
}

struct Shared {
    run: Mutex<Run>,
    /// Signalled when a job may start or the run ended.
    changed: Condvar,
}

impl Shared {
    /// Wakes `n` idle threads. A thread waits only after it found no job
    /// under the lock, so one that may start while every thread is busy is
    /// taken by the next to finish.
    fn wake(&self, n: usize) {
        for _ in 0..n {
            self.changed.notify_one();
        }
    }
}

/// Does jobs, the earliest first, until none is left or one panicked. Cost per
/// job: one O(log n) pop and one end under the lock, and one wakeup of an idle
/// thread per job that may start.
fn job_thread(shared: &Shared, maps: &Arc<Maps>, exec: &Exec<'_>) {
    MAPS.set(Some(Arc::clone(maps)));
    let mut run = lock(&shared.run);
    while run.failed.is_none() {
        let Some(Reverse(k)) = run.ready.pop() else {
            if run.running == 0 {
                break;
            }
            run = shared
                .changed
                .wait(run)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            continue;
        };
        run.running += 1;
        run.work += 1;
        drop(run);
        maps.take(-1);
        let ready = || {
            let started = lock(&shared.run).told(k, false);
            shared.wake(started);
        };
        let ran = catch_unwind(AssertUnwindSafe(|| exec(k, &ready)));
        maps.take(1);
        run = lock(&shared.run);
        run.running -= 1;
        let started = match ran {
            Ok(()) => run.told(k, true),
            Err(payload) => {
                run.failed.get_or_insert(payload);
                0
            }
        };
        // This thread takes one of the jobs that it let start.
        shared.wake(started.saturating_sub(1));
    }
    // The run ended: every idle thread checks.
    shared.changed.notify_all();
    drop(run);
    MAPS.set(None);
}

/// A worker's stack, which `hd` gives its command thread too. A syntax
/// walk recurses once per nesting level, and a chain link is one or two
/// levels. At the parser's limit of 10,000 links (`grammar.limit.chain`),
/// checking `f()()...` needs 12 to 16 MiB in a dev build, and 32 MiB is
/// twice that; a main thread's 8 MiB overflowed. Untouched stack pages
/// cost no RSS, so the size costs address space only. Graph threads and
/// map workers each get one.
pub const WORKER_STACK: usize = 32 * 1024 * 1024;

/// Gives `f` how many threads it may keep busy, and runs it on a thread of its
/// own, whose batched maps run on as many workers. A nested call, from a task
/// or a map item, runs it here on one thread, maps included, and so does one
/// whose threads cannot be made.
pub fn run<R: Send>(threads: usize, f: impl FnOnce(usize) -> R + Send) -> R {
    let maps = (!nested()).then(|| maps_of(threads.max(1))).flatten();
    let f = Mutex::new(Some(f));
    let once = |threads: usize| {
        let f = lock(&f).take().expect("it runs once");
        f(threads)
    };
    if let Some(maps) = maps {
        let ran = std::thread::scope(|scope| {
            let thread = std::thread::Builder::new()
                .name("hd-task-0".to_owned())
                .stack_size(WORKER_STACK)
                .spawn_scoped(scope, || {
                    MAPS.set(Some(Arc::clone(&maps)));
                    maps.take(-1);
                    once(threads.max(1))
                });
            thread.ok().map(std::thread::ScopedJoinHandle::join)
        });
        match ran {
            Some(Ok(ran)) => return ran,
            Some(Err(payload)) => resume_unwind(payload),
            None => {}
        }
    }
    let _caller = CallerRun(CALLER_RUN.replace(true));
    once(1)
}

/// Whether this thread runs a task or a map item.
fn nested() -> bool {
    CALLER_RUN.get() || MAP_WORKER.get() || MAPS.with_borrow(Option::is_some)
}

/// `threads` map workers, whose turns are all to spare. Named, so a panic or a
/// stack overflow names the kind of thread.
fn maps_of(threads: usize) -> Option<Arc<Maps>> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|k| format!("hd-map-{k}"))
        .stack_size(WORKER_STACK)
        .start_handler(move |_| {
            MAP_WORKER.set(true);
            MAP_WIDTH.set(threads);
        })
        .build()
        .ok()?;
    Some(Arc::new(Maps {
        pool,
        spare: AtomicIsize::new(isize::try_from(threads).expect("threads")),
    }))
}

/// Does `jobs` on `threads` threads, with as many map workers for their
/// batched maps. A job's panic stops the run and resumes here. A nested call,
/// from a job or a map item, does them in order on its caller, maps included,
/// and so does one whose threads cannot be made. Any other caller, a rayon
/// worker included, only waits, so the run's stack depth never depends on the
/// caller's.
pub fn run_pool(jobs: Jobs, threads: usize, exec: &Exec<'_>) {
    counted(jobs, threads, exec);
}

/// [`run_pool`], and the work that it counted.
fn counted(jobs: Jobs, threads: usize, exec: &Exec<'_>) -> usize {
    let count = jobs.0.len();
    let on_caller = || {
        let _caller = CallerRun(CALLER_RUN.replace(true));
        (0..count).for_each(|k| exec(k, &|| ()));
        count
    };
    let threads = threads.max(1);
    // Its jobs may wait for state that the calling job holds, and more threads
    // would oversubscribe the run.
    let maps = (!nested()).then(|| maps_of(threads)).flatten();
    let Some(maps) = &maps else {
        return on_caller();
    };
    let ready = |(k, job): (usize, &Job)| (job.waits == 0).then_some(Reverse(k));
    let shared = Shared {
        run: Mutex::new(Run {
            ready: jobs.0.iter().enumerate().filter_map(ready).collect(),
            jobs: jobs.0,
            running: 0,
            failed: None,
            work: 0,
        }),
        changed: Condvar::new(),
    };
    let run = &shared;
    let started = std::thread::scope(|scope| {
        (0..threads)
            .map_while(|k| {
                std::thread::Builder::new()
                    .name(format!("hd-task-{k}"))
                    .stack_size(WORKER_STACK)
                    .spawn_scoped(scope, move || job_thread(run, maps, exec))
                    .ok()
            })
            .count()
    });
    let run = (shared.run.into_inner()).unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(payload) = run.failed {
        resume_unwind(payload);
    }
    if started == 0 {
        return on_caller();
    }
    run.work
}

#[cfg(test)]
mod tests {
    use super::{After, Jobs, counted, lock, run, run_pool};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// `n` jobs that wait for none.
    fn free(n: usize) -> Jobs {
        let mut jobs = Jobs::default();
        for _ in 0..n {
            jobs.add(&[]);
        }
        jobs
    }

    #[test]
    fn nested_jobs_and_their_maps_stay_on_the_callers_thread() {
        for workers in [1, 2] {
            run(workers, |_| {
                let caller = std::thread::current().id();
                assert_eq!(crate::sched::task_threads(), workers);
                let ran = AtomicUsize::new(0);
                run_pool(free(4), 2, &|_, _| {
                    assert_eq!(std::thread::current().id(), caller);
                    assert_eq!(crate::sched::task_threads(), 1);
                    let input = (0..1_000).collect::<Vec<_>>();
                    let output = crate::sched::par_map(&input, |item| {
                        assert_eq!(std::thread::current().id(), caller);
                        item + 1
                    });
                    assert_eq!(output.len(), input.len());
                    ran.fetch_add(1, Ordering::Relaxed);
                });
                assert_eq!(ran.into_inner(), 4);
                assert!(!super::on_caller());
                assert_eq!(crate::sched::task_threads(), workers);
            });
        }
    }

    /// #2423: a job waiting for its map runs nothing else on its stack, so a
    /// job never starts on another job's frames, and a map item never on a
    /// job's. When tasks were rayon jobs, a task waiting in its map's `join`
    /// ran the queued tasks on top of its own frames.
    #[test]
    fn jobs_and_map_items_never_run_on_a_jobs_frames() {
        use std::cell::Cell;
        thread_local! {
            static IN_JOB: Cell<bool> = const { Cell::new(false) };
        }
        let stacked = AtomicUsize::new(0);
        run_pool(free(68), 2, &|k, _| {
            if IN_JOB.replace(true) {
                stacked.fetch_add(1, Ordering::Relaxed);
            }
            if k < 4 {
                let items = (0..64).collect::<Vec<u32>>();
                crate::sched::par_map(&items, |_| {
                    if IN_JOB.get() {
                        stacked.fetch_add(1, Ordering::Relaxed);
                    }
                    std::thread::sleep(std::time::Duration::from_micros(200));
                });
            }
            IN_JOB.set(false);
        });
        assert_eq!(stacked.load(Ordering::Relaxed), 0);
    }

    /// A run from a rayon worker only waits: its jobs run on the run's own
    /// threads, and the worker runs no job of its own pool meanwhile, which
    /// could wait for a lock its suspended caller holds.
    #[test]
    fn a_run_from_a_rayon_worker_leaves_the_worker_waiting()
    -> Result<(), rayon::ThreadPoolBuildError> {
        use std::sync::TryLockError;

        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build()?;
        let held = Mutex::new(());
        let helped = AtomicBool::new(false);
        pool.scope(|scope| {
            let caller = std::thread::current().id();
            let guard = lock(&held);
            // cost: one queued outer task in this regression.
            scope.spawn(|_| {
                helped.store(
                    matches!(held.try_lock(), Err(TryLockError::WouldBlock)),
                    Ordering::SeqCst,
                );
            });
            run_pool(free(1), 2, &|_, _| {
                assert_ne!(std::thread::current().id(), caller);
                assert_eq!(crate::sched::task_threads(), 2);
            });
            drop(guard);
        });
        assert!(!helped.load(Ordering::SeqCst));
        Ok(())
    }

    #[test]
    fn a_panic_stops_the_run_and_resumes_on_the_caller() {
        struct Failure;
        let failure = std::panic::catch_unwind(|| {
            let mut jobs = free(1);
            jobs.add(&[After::Done(0)]);
            run_pool(jobs, 2, &|k, _| {
                assert_eq!(k, 0);
                std::panic::panic_any(Failure)
            });
        });
        assert!(failure.is_err_and(|payload| payload.is::<Failure>()));
    }

    #[test]
    fn a_nested_panic_restores_parallel_maps() {
        run(2, |_| {
            let failure = std::panic::catch_unwind(|| {
                run_pool(free(1), 2, &|_, _| std::panic::panic_any(()));
            });
            assert!(failure.is_err());
            assert!(!super::on_caller());
            assert_eq!(crate::sched::task_threads(), 2);
        });
    }

    /// `width` chains, whose links wait in turn until the one before is ready
    /// or ended: each starts once, after it. One start for a job and one end
    /// for a wait, whatever the shape.
    #[test]
    fn each_job_runs_once_after_what_it_waits_for_at_linear_cost() {
        for depth in [1, 20] {
            let work = |width: usize| {
                let mut jobs = Jobs::default();
                let mut waits = Vec::new();
                for _ in 0..width {
                    for link in 0..depth {
                        let last = waits.len().wrapping_sub(1);
                        let after = match link {
                            0 => None,
                            k if k % 2 == 0 => Some(After::Done(last)),
                            _ => Some(After::Ready(last)),
                        };
                        jobs.add(after.as_slice());
                        waits.push(after);
                    }
                }
                let said = |n| (0..n).map(|_| AtomicBool::new(false)).collect::<Vec<_>>();
                let (ready, done) = (said(waits.len()), said(waits.len()));
                let work = counted(jobs, 4, &|k, tell| {
                    match waits[k] {
                        None => {}
                        Some(After::Ready(on)) => assert!(ready[on].load(Ordering::SeqCst)),
                        Some(After::Done(on)) => assert!(done[on].load(Ordering::SeqCst)),
                    }
                    assert!(!ready[k].swap(true, Ordering::SeqCst));
                    tell();
                    done[k].store(true, Ordering::SeqCst);
                });
                assert!(done.iter().all(|done| done.load(Ordering::SeqCst)));
                assert_eq!(work, 2 * waits.len() - width);
                work
            };
            assert_eq!(work(1_000), 4 * work(250));
        }
    }
}

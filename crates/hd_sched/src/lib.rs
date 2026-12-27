#![forbid(unsafe_code)]
//! `hd_sched`: the threads that a run keeps busy (`crates/hd_sched/DESIGN.md`
//! §6.2): the maps inside one task and, with the feature `threads`, their pool
//! and jobs that wait for one another. Which jobs a run has, and in which order
//! they start, its loop says (`selfhost/src/graph/job.hd`).

#[cfg(feature = "threads")]
pub mod pool;

/// The threads a batched parallel iterator inside a task could use now
/// (§6.2): this one and the run's spare turns ([`pool`]'s `Maps`) when this
/// thread runs a pool task, else 1. A map item, a nested graph and any
/// other thread, a rayon worker included, map in order.
#[must_use]
pub fn task_threads() -> usize {
    #[cfg(feature = "threads")]
    if let Some(maps) = pool::maps() {
        return 1 + maps.spare().min(maps.pool().current_num_threads() - 1);
    }
    1
}

/// The threads of the run's map pool this thread maps on, as a graph
/// thread, or works for, as a map worker; 1 on any other thread. A table
/// the run's maps share sizes its shards by it (`hd_base::sharded`).
#[must_use]
pub fn map_width() -> usize {
    #[cfg(feature = "threads")]
    return pool::width();
    #[cfg(not(feature = "threads"))]
    1
}

/// The fewest items of one map job when `helpers` borrowed turns join the
/// caller's: one job per turn while some turns are busy elsewhere, so a
/// map keeps no more workers busy than it holds turns (one, the caller's,
/// when it borrowed none); rayon's own split when the whole pool is free.
#[cfg(feature = "threads")]
fn job_items(len: usize, helpers: usize, threads: usize) -> usize {
    if helpers + 1 >= threads {
        1
    } else {
        len.div_ceil(helpers + 1)
    }
}

/// Maps `items` inside one task (§6.2 granularity rule): on the run's map
/// pool, on the caller's turn and the spare turns it can borrow, else in
/// order on this thread. Either way the output is in item order.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    #[cfg(feature = "threads")]
    if let Some(maps) = pool::maps() {
        use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
        let threads = maps.pool().current_num_threads();
        let lease = maps.lease(items.len().saturating_sub(1).min(threads - 1));
        let min = job_items(items.len(), lease.n, threads);
        return maps
            .pool()
            .install(|| items.par_iter().with_min_len(min).map(f).collect());
    }
    items.iter().map(f).collect()
}

/// Runs `f` on each of `items` with its index, as [`par_map`] maps: on
/// the run's map pool with the turns it holds, else in order.
/// Each call owns its item, so the items end the same at any thread count.
pub fn par_each_mut<T: Send>(items: &mut [T], f: impl Fn(usize, &mut T) + Sync + Send) {
    #[cfg(feature = "threads")]
    if let Some(maps) = pool::maps() {
        use rayon::iter::{IndexedParallelIterator, IntoParallelRefMutIterator, ParallelIterator};
        // A job of at least 16 items: one split per small function costs
        // more than its cleanup.
        const MIN: usize = 16;
        let threads = maps.pool().current_num_threads();
        let lease = maps.lease((items.len() / MIN).saturating_sub(1).min(threads - 1));
        let min = job_items(items.len(), lease.n, threads).max(MIN);
        maps.pool().install(|| {
            items
                .par_iter_mut()
                .with_min_len(min)
                .enumerate()
                .for_each(|(k, item)| f(k, item));
        });
        return;
    }
    items
        .iter_mut()
        .enumerate()
        .for_each(|(k, item)| f(k, item));
}

/// The order in which the jobs of a run on one thread start (§6.2,
/// `selfhost/src/graph/turns.hd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialOrder {
    /// In the order they were asked for.
    Fifo,
    /// Highest rank first, then as they were asked for (§6.3).
    Priority,
    /// A seeded random choice: finds order dependence without threads (§8.1).
    Shuffled(u64),
}

//! Opt-in work counters for generated complexity regressions.
//! Normal runs keep no count. A serial driver run stays
//! on the calling thread, so each test measures independently.

use std::cell::Cell;

thread_local! {
    static TYPE_NODES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the type nodes visited on this thread by the solver's folds,
/// substituting parameters (`Types::subst`) and the `Copy` row's parts:
/// one per node walked, not per memo hit.
/// Use the driver's serial executor to measure a whole build.
pub fn count_type_nodes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&TYPE_NODES, run)
}

/// One type node walked.
pub(crate) fn type_node() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
    hd_base::work::tally(&TYPE_NODES, 1);
}

#[cfg(feature = "testing")]
#[path = "../tests/support/context_map_work.rs"]
mod context_map_work;
#[cfg(feature = "testing")]
pub(crate) use context_map_work::context_map_step;
#[cfg(feature = "testing")]
pub use context_map_work::count_context_map_steps;
#[cfg(not(feature = "testing"))]
#[inline]
pub(crate) fn context_map_step() {}

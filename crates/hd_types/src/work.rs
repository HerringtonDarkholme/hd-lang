//! Opt-in work counters for generated complexity regressions, as
//! `hd_check::work`. Normal runs keep no count. A serial driver run stays
//! on the calling thread, so each test measures independently.

use std::cell::Cell;

thread_local! {
    static TYPE_NODES: Cell<Option<u64>> = const { Cell::new(None) };
    static RESOLVE_NODES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENV_LINKS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the clauses [`crate::solver::ParamEnv::renew_key`] links on
/// this thread: the work of keeping environment keys current.
pub fn count_env_links<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&ENV_LINKS, run)
}

/// `n` clauses linked into environment keys.
pub(crate) fn env_links(n: usize) {
    hd_base::work::tally(&ENV_LINKS, n);
}

/// Count the type nodes `InferTable::resolve` walks on this thread: the
/// share of [`count_type_nodes`] that resolving inference variables
/// takes, one per node not answered by a memo.
pub fn count_resolve_nodes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&RESOLVE_NODES, run)
}

/// One type node `InferTable::resolve` walked.
pub(crate) fn resolve_node() {
    hd_base::work::tally(&RESOLVE_NODES, 1);
    type_node();
}

/// Count the type nodes that resolving, folding and walking inference
/// variables visit on this thread (`InferTable::resolve`, the occurs
/// check, the solver's folds), substituting parameters (`Types::subst`),
/// the `Copy` row's parts, and the checker's `normalize_deep` and
/// instantiation-cycle walks: one per node walked, not per memo hit.
/// Use the driver's serial executor to measure a whole build.
pub fn count_type_nodes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&TYPE_NODES, run)
}

/// One type node walked; public so the checker's own walks count.
pub fn type_node() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
    hd_base::work::tally(&TYPE_NODES, 1);
}

thread_local! {
    static VIEW_SLOTS: Cell<Option<u64>> = const { Cell::new(None) };
    static BLANKET_TESTS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the sealed-blanket membership tests impl selection makes on this
/// thread (`trait.target.sealed-blanket`): one per blanket head a goal on
/// a concrete type meets. A trait with no blanket costs none.
pub fn count_blanket_tests<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&BLANKET_TESTS, run)
}

/// One sealed-blanket membership test.
pub(crate) fn blanket_test() {
    hd_base::work::tally(&BLANKET_TESTS, 1);
}

/// Count the unit slots of impl views that `Impls::tables_at` reads on
/// this thread. Use the driver's serial executor to measure a whole build.
pub fn count_view_slots<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&VIEW_SLOTS, run)
}

/// `n` unit slots of an impl view read.
pub fn view_slots(n: usize) {
    hd_base::work::tally(&VIEW_SLOTS, n);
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

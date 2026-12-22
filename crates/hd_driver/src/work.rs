//! Opt-in work counters of the driver's own steps, as `hd_types::work`.
//! Normal runs keep no count. A serial driver run stays on the calling
//! thread, so each test measures independently.

use hd_base::work::{count, tally};
use std::cell::Cell;

thread_local! {
    static ROOT_LOOKUPS: Cell<Option<u64>> = const { Cell::new(None) };
    static INIT_ORDER_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static TARGET_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static TARGET_MISSES: Cell<Option<u64>> = const { Cell::new(None) };
    static LAYOUT_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static EMISSIONS: Cell<Option<u64>> = const { Cell::new(None) };
    static EFFECT_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static POSITION_MODULE_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static TYPE_DEF_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the types whose declaration set the unit fingerprints make on
/// this thread (`unit_decls::TypeDefs`): one per distinct type for the
/// run, however many bodies and units name it (#3342).
pub fn count_type_def_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&TYPE_DEF_VISITS, run)
}

/// `n` types' declaration sets made.
pub(crate) fn type_def_visits(n: u64) {
    tally(&TYPE_DEF_VISITS, usize::try_from(n).unwrap_or(usize::MAX));
}

/// Counts the collect step's root lookups on this thread: each extra root
/// added or found, each init's instance looked up, and each host-ref key
/// probed. Each is one hash probe, so the count is the step's work.
pub fn count_root_lookups<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ROOT_LOOKUPS, run)
}

/// One root lookup of the collect step.
pub(crate) fn root_lookup() {
    hd_base::work::add(hd_base::work::Counter::RootLookups, 1);
    tally(&ROOT_LOOKUPS, 1);
}

/// Counts the steps of the init order on this thread: each module, cycle
/// and cycle edge the global order visits, and each cycle and edge a
/// root's restriction of it visits.
pub fn count_init_order_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&INIT_ORDER_STEPS, run)
}

/// `n` steps of the init order.
pub(crate) fn init_order_steps(n: usize) {
    hd_base::work::add(hd_base::work::Counter::InitOrderSteps, n as u64);
    tally(&INIT_ORDER_STEPS, n);
}

/// Counts the ownership passes' layout questions on this thread: each
/// probe of the run's layout memo (`Run::own_types`), and each entry it
/// makes from a type's parts.
pub fn count_layout_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LAYOUT_PROBES, run)
}

/// One probe of the layout memo, or one entry made.
pub(crate) fn layout_probe() {
    tally(&LAYOUT_PROBES, 1);
}

/// Counts backend module emissions, including provider selection.
pub fn count_emissions<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMISSIONS, run)
}

pub(crate) fn emission() {
    tally(&EMISSIONS, 1);
}

/// Counts the steps of the inliner's resolved effects on this thread
/// (`Env::resolved_effects`): each call its walk visits or solves.
pub fn count_effect_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EFFECT_STEPS, run)
}

/// One step of the resolved effects' walk.
pub(crate) fn effect_step() {
    tally(&EFFECT_STEPS, 1);
}

#[cfg(feature = "testing")]
#[path = "../tests/support/context_work.rs"]
mod contexts;
#[cfg(feature = "testing")]
pub use contexts::{ContextWork, count_context_work};
#[cfg(feature = "testing")]
pub(crate) use contexts::{context_graph_step, context_item_step};
#[cfg(not(feature = "testing"))]
#[inline]
pub(crate) fn context_graph_step() {}
#[cfg(not(feature = "testing"))]
#[inline]
pub(crate) fn context_item_step() {}

/// Ownership trait call target probes and full resolutions, on this thread.
pub fn count_targets<R>(run: impl FnOnce() -> R) -> (R, u64, u64) {
    let ((result, probes), misses) = count(&TARGET_MISSES, || count(&TARGET_PROBES, run));
    (result, probes, misses)
}

pub(crate) fn target_probe(miss: bool) {
    tally(&TARGET_PROBES, 1);
    if miss {
        tally(&TARGET_MISSES, 1);
    }
}

/// Counts the module paths [`crate::Positions`] compares on this thread
/// to find the module of an item: one probe of its index per path tried.
pub fn count_position_module_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&POSITION_MODULE_PROBES, run)
}

pub(crate) fn position_module_probe() {
    tally(&POSITION_MODULE_PROBES, 1);
}

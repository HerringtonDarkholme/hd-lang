//! Opt-in work counters of the driver's own steps, as `hd_types::work`.
//! Normal runs keep no count. A serial driver run stays on the calling
//! thread, so each test measures independently.

use hd_base::work::{count, tally};
use std::cell::Cell;

thread_local! {
    static ROOT_LOOKUPS: Cell<Option<u64>> = const { Cell::new(None) };
    static EMISSIONS: Cell<Option<u64>> = const { Cell::new(None) };
    static STAGE_ASKS: Cell<Option<u64>> = const { Cell::new(None) };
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

/// Counts a fixture's visits of its instances and definitions on this thread,
/// each one probe.
pub fn count_root_lookups<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ROOT_LOOKUPS, run)
}

/// One such visit.
#[cfg(feature = "fixtures")]
pub(crate) fn root_lookup() {
    hd_base::work::add(hd_base::work::Counter::RootLookups, 1);
    tally(&ROOT_LOOKUPS, 1);
}

/// Counts backend module emissions, including provider selection.
pub fn count_emissions<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMISSIONS, run)
}

pub(crate) fn emission() {
    tally(&EMISSIONS, 1);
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

/// Counts the questions the optimizer's stage asks on this thread.
pub fn count_stage_asks<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&STAGE_ASKS, run)
}

pub(crate) fn stage_ask() {
    tally(&STAGE_ASKS, 1);
}

/// Counts the module paths [`crate::Positions`] compares on this thread
/// to find the module of an item: one probe of its index per path tried.
pub fn count_position_module_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&POSITION_MODULE_PROBES, run)
}

pub(crate) fn position_module_probe() {
    tally(&POSITION_MODULE_PROBES, 1);
}

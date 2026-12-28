//! Opt-in work counters of the driver's own steps.
//! Normal runs keep no count. A serial driver run stays on the calling
//! thread, so each test measures independently.

use hd_base::work::{count, tally};
use std::cell::Cell;

thread_local! {
    static ROOT_LOOKUPS: Cell<Option<u64>> = const { Cell::new(None) };
    static EMISSIONS: Cell<Option<u64>> = const { Cell::new(None) };
    static STAGE_ASKS: Cell<Option<u64>> = const { Cell::new(None) };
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

/// Counts the questions the optimizer's stage asks on this thread.
pub fn count_stage_asks<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&STAGE_ASKS, run)
}

pub(crate) fn stage_ask() {
    tally(&STAGE_ASKS, 1);
}

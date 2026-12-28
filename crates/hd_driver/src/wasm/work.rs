//! Opt-in work counters for generated complexity regressions. A normal
//! build leaves these counters disabled; a serial driver run emits on
//! the calling thread, so each test measures on its own.

use std::cell::Cell;

use hd_base::work::{count, tally as add};

thread_local! {
    static EMISSION: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the emit stage's steps on this thread, as its answers say: a unit
/// per instruction, table entry, count or loan it visits
/// (`selfhost/src/emit/emitter.hd`).
pub fn count_emission<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMISSION, run)
}

/// Adds the `steps` that an emission says it took.
pub fn emission(steps: u64) {
    add(&EMISSION, usize::try_from(steps).unwrap_or(usize::MAX));
}

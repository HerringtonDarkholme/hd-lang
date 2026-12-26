//! Opt-in work counters for generated complexity regressions. A normal
//! build leaves these counters disabled; a serial driver run emits on
//! the calling thread, so each test measures on its own.

use std::cell::Cell;

use hd_base::work::{count, tally as add};

thread_local! {
    static EMISSION: Cell<Option<u64>> = const { Cell::new(None) };
    static ENTRY_ROOTS: Cell<Option<u64>> = const { Cell::new(None) };
    static CLOSURE_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
    static SHIMS_EMITTED: Cell<Option<u64>> = const { Cell::new(None) };
    static BODY_CALLS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the emit stage's steps on this thread, as its answers say: a unit
/// per instruction, table entry, count or loan it visits
/// (`selfhost/src/emit/emitter.hd`).
pub fn count_emission<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMISSION, run)
}

pub(crate) fn emission(steps: u64) {
    add(&EMISSION, usize::try_from(steps).unwrap_or(usize::MAX));
}

/// Counts the count shims the link emits on this thread rather than
/// takes from the unit store (`emit::shims`).
pub fn count_shims_emitted<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SHIMS_EMITTED, run)
}

pub(crate) fn shim_emitted() {
    add(&SHIMS_EMITTED, 1);
}

/// Counts the bodies whose calls the link asks the program about on this
/// thread: one per body it emits a unit of (`ported::BodyCalls`).
pub fn count_body_calls<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&BODY_CALLS, run)
}

pub(crate) fn body_calls() {
    add(&BODY_CALLS, 1);
}

/// Counts the types whose closure set the emit units' keys make on this
/// thread (`units::closures_in`): one per distinct type for the link,
/// however many instances name it (#3342).
pub fn count_closure_type_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&CLOSURE_TYPE_VISITS, run)
}

pub(crate) fn closure_type_visits(n: u64) {
    add(
        &CLOSURE_TYPE_VISITS,
        usize::try_from(n).unwrap_or(usize::MAX),
    );
}

/// Counts indexed case items and entry-root membership probes.
pub fn count_entry_roots<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ENTRY_ROOTS, run)
}

/// Records index construction or membership work for entry selection.
pub fn entry_roots(n: usize) {
    add(&ENTRY_ROOTS, n);
}

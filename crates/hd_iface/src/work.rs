//! Opt-in work counters for generated complexity regressions.
//! Normal runs keep no count. A serial driver run stays
//! on the calling thread, so each test measures independently.
//!
//! They count what the Rust stages ask of declarations. The resolver's own
//! steps are counted in hd (`Names.work`, `selfhost/src/resolve/unit.hd`).

use std::cell::Cell;

thread_local! {
    static DERIVE_WORK: Cell<Option<u64>> = const { Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    static DECLARATION_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the type nodes that declaration walks visit on this thread.
#[cfg(test)]
pub(crate) fn count_declaration_type_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&DECLARATION_TYPE_VISITS, run)
}

/// Count the steps that finding a declaration's derived implementations
/// takes on this thread.
pub fn count_derive_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&DERIVE_WORK, run)
}

/// `n` units of derivation lookup work.
pub(crate) fn derive_work(n: usize) {
    hd_base::work::add(hd_base::work::Counter::DeriveWork, n as u64);
    hd_base::work::tally(&DERIVE_WORK, n);
}

/// One type node a declaration walk visits.
pub(crate) fn declaration_type_visit() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
    #[cfg(test)]
    hd_base::work::tally(&DECLARATION_TYPE_VISITS, 1);
}

//! Opt-in work counters for generated complexity regressions.
//! Normal runs keep no count.

use std::cell::Cell;

thread_local! {
    static LEXED_BYTES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the source bytes of the files that a stage lexes for this thread,
/// each when its columns are taken: a text lexed once counts its length once
/// (#2625).
pub fn count_lexed_bytes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    crate::work::count(&LEXED_BYTES, run)
}

/// `n` source bytes lexed.
pub(crate) fn lexed_bytes(n: usize) {
    crate::work::add(crate::work::Counter::LexedBytes, n as u64);
    crate::work::tally(&LEXED_BYTES, n);
}

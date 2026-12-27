//! Opt-in work counters for generated complexity regressions.
//! Normal runs keep no count.

use std::cell::Cell;

thread_local! {
    static LEXED_BYTES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the source bytes [`crate::lex`] or a stage reads on this thread,
/// a stage's when its columns are taken: a text lexed once counts its
/// length once (#2625).
pub fn count_lexed_bytes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&LEXED_BYTES, run)
}

/// `n` source bytes lexed.
pub(crate) fn lexed_bytes(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LexedBytes, n as u64);
    hd_base::work::tally(&LEXED_BYTES, n);
}

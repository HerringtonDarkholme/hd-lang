//! Opt-in work counters for generated complexity regressions, as
//! `hd_check::work`. Normal runs keep no count.

use std::cell::Cell;

thread_local! {
    static SKIM_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static LEXED_BYTES: Cell<Option<u64>> = const { Cell::new(None) };
    static COLUMNS: Cell<Option<u64>> = const { Cell::new(None) };
    static COLUMN_BYTES: Cell<Option<u64>> = const { Cell::new(None) };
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

/// Count the steps of the skim's per-range passes on this thread
/// ([`crate::skim`]): each `use` line and each `tests:` block of the
/// merge that places the lines, and each function body and each `by`
/// implementation of the merge that places the bodies.
pub fn count_skim_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&SKIM_STEPS, run)
}

/// One skim step.
pub(crate) fn skim_step() {
    hd_base::work::tally(&SKIM_STEPS, 1);
}

/// Counts the column copies [`crate::columns::Columns::put`] makes on
/// this thread, and the bytes they copy: a stage's output is taken with
/// one copy per column, so the bytes are its columns' bytes once (#3389).
pub fn count_column_copies<R>(run: impl FnOnce() -> R) -> (R, u64, u64) {
    let ((result, bytes), columns) =
        hd_base::work::count(&COLUMNS, || hd_base::work::count(&COLUMN_BYTES, run));
    (result, columns, bytes)
}

/// One column of `n` bytes copied out of a stage. (`HD_WORK`'s
/// `stage_copies` counts the provider's copies, `hd_command`'s.)
pub(crate) fn column_copy(n: usize) {
    hd_base::work::tally(&COLUMNS, 1);
    hd_base::work::tally(&COLUMN_BYTES, n);
}

//! Opt-in work counters for generated complexity regressions, as
//! `hd_check::work`. Normal runs keep no count.

use std::cell::Cell;

thread_local! {
    static LINES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the steps `run` takes on this thread to map manifest key offsets
/// to lines: the bytes of the line table built once per manifest, plus one
/// per key looked up.
pub fn count_manifest_line_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&LINES, run)
}

/// The line table of a manifest of `bytes` bytes was built.
pub(crate) fn line_table(bytes: usize) {
    hd_base::work::tally(&LINES, bytes);
}

/// One key's line was looked up.
pub(crate) fn line_lookup() {
    hd_base::work::tally(&LINES, 1);
}

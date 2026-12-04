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
    let previous = LINES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LINES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

fn add(n: u64) {
    LINES.with(|c| {
        if let Some(t) = c.get() {
            c.set(Some(t + n));
        }
    });
}

/// The line table of a manifest of `bytes` bytes was built.
pub(crate) fn line_table(bytes: usize) {
    add(bytes as u64);
}

/// One key's line was looked up.
pub(crate) fn line_lookup() {
    add(1);
}

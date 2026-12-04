thread_local! {
    static CONTEXT_MAP_STEPS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Counts actual persistent-context map union nodes on this thread.
pub fn count_context_map_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&CONTEXT_MAP_STEPS, run)
}
pub(crate) fn context_map_step() {
    hd_base::work::tally(&CONTEXT_MAP_STEPS, 1);
}

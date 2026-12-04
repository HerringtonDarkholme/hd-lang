use std::cell::Cell;
thread_local! {
    static METHOD_CONTEXT_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts method-context registrations and persistent-map union nodes.
/// Normal compiler runs retain no counter or table.
pub fn count_method_context_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let ((result, maps), steps) = hd_base::work::count(&METHOD_CONTEXT_STEPS, || {
        hd_types::work::count_context_map_steps(run)
    });
    (result, steps + maps)
}

pub(crate) fn method_context_step() {
    hd_base::work::tally(&METHOD_CONTEXT_STEPS, 1);
}

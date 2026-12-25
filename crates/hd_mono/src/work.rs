//! An opt-in work counter for generated complexity regressions. A normal
//! build reads an empty thread-local once per type it hashes or walks; a
//! serial driver run collects on the calling thread, so each test
//! measures on its own.

use std::cell::Cell;

/// Work in emission, conversion enumeration and path queries of
/// instantiated dyn supertrait DAGs. Count real requests/edges, not only
/// successfully interned final tables: duplicate traversal must be visible.
#[derive(Clone, Copy, Debug, Default)]
pub struct DynWork {
    pub emitted: u64,
    pub paths: u64,
    pub conversions: u64,
}

thread_local! {
    static DYN_WORK: Cell<Option<DynWork>> = const { Cell::new(None) };
}

pub fn count_dyn_work<R>(run: impl FnOnce() -> R) -> (R, DynWork) {
    struct Restore(Option<DynWork>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DYN_WORK.set(self.0);
        }
    }
    let restore = Restore(DYN_WORK.replace(Some(DynWork::default())));
    let result = run();
    let work = DYN_WORK.get().unwrap_or_default();
    drop(restore);
    (result, work)
}

fn dyn_add(n: usize, field: impl FnOnce(&mut DynWork) -> &mut u64) {
    DYN_WORK.with(|cell| {
        if let Some(mut work) = cell.get() {
            *field(&mut work) += n as u64;
            cell.set(Some(work));
        }
    });
}

pub fn dyn_emit(n: usize) {
    dyn_add(n, |w| &mut w.emitted);
}
pub fn dyn_path(n: usize) {
    dyn_add(n, |w| &mut w.paths);
}
pub fn dyn_conversion(n: usize) {
    dyn_add(n, |w| &mut w.conversions);
}

thread_local! {
    static TYPE_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the type nodes collection walks while `run` runs on this
/// thread: one per digest [`crate::layout::canon`] computes, and one per
/// type `items_in` visits. Both are linear in the distinct types they
/// reach, so a type that doubles per level costs a step per level, not
/// per leaf.
pub fn count_type_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&TYPE_STEPS, run)
}

/// One type node walked.
pub(crate) fn type_step() {
    hd_base::work::add(hd_base::work::Counter::TypeSteps, 1);
    hd_base::work::tally(&TYPE_STEPS, 1);
}

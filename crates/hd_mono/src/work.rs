//! An opt-in work counter for generated complexity regressions. A normal
//! build reads an empty thread-local once per type it hashes or walks; a
//! serial driver run collects on the calling thread, so each test
//! measures on its own.

use std::cell::Cell;

/// Actual work in declaration-fact context admission. Counts include rejected
/// candidates, so a no-find or cyclic proof cannot hide speculative expansion.
#[derive(Clone, Copy, Debug, Default)]
pub struct FactWork {
    pub candidates: u64,
    pub clones: u64,
    pub forwarding_clones: u64,
    pub proof_rows: u64,
    pub copied_fact_strings: u64,
    pub unroll_budget: u64,
    pub unroll_spent: u64,
    pub flag_rows: u64,
    pub flag_equalities: u64,
    pub proven_receivers: u64,
    pub proven_downcasts: u64,
    pub candidate_rows: u64,
    pub candidate_edges: u64,
    pub productivity_edges: u64,
}

thread_local! {
    static FACT_WORK: Cell<Option<FactWork>> = const { Cell::new(None) };
}

pub fn count_fact_work<R>(run: impl FnOnce() -> R) -> (R, FactWork) {
    struct Restore(Option<FactWork>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FACT_WORK.set(self.0);
        }
    }
    let restore = Restore(FACT_WORK.replace(Some(FactWork::default())));
    let result = run();
    let counted = FACT_WORK.get().unwrap_or_default();
    drop(restore);
    (result, counted)
}

pub(crate) fn fact_work(update: impl FnOnce(&mut FactWork)) {
    FACT_WORK.with(|cell| {
        if let Some(mut work) = cell.get() {
            update(&mut work);
            cell.set(Some(work));
        }
    });
}

/// Work in collection, emission, conversion enumeration and path queries of
/// instantiated dyn supertrait DAGs. Count real requests/edges, not only
/// successfully interned final tables: duplicate traversal must be visible.
#[derive(Clone, Copy, Debug, Default)]
pub struct DynWork {
    pub collected: u64,
    pub emitted: u64,
    pub paths: u64,
    pub conversions: u64,
    /// Table slots left pending and resolved when a later call through a
    /// trait value first names their method (`Cx::note_dyn`).
    pub late_slots: u64,
    /// Table slots the exclusive-copy scan looks at once all calls are
    /// known (`Cx::exclusive_slots`).
    pub exclusive_slots: u64,
    /// Tables, traits and records the slot facts fold visits
    /// (`Cx::fold_slot_facts`).
    pub folded: u64,
    /// Methods scanned while collecting each returned host handle's
    /// inherited default bodies (`Cx::note_host_defaults`).
    pub host_defaults: u64,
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

pub fn dyn_collect(n: usize) {
    dyn_add(n, |w| &mut w.collected);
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
pub fn dyn_slot(n: usize) {
    dyn_add(n, |w| &mut w.late_slots);
}
pub fn dyn_exclusive_slot(n: usize) {
    dyn_add(n, |w| &mut w.exclusive_slots);
}
pub fn dyn_fold(n: usize) {
    dyn_add(n, |w| &mut w.folded);
}
pub fn dyn_host_defaults(n: usize) {
    dyn_add(n, |w| &mut w.host_defaults);
}

thread_local! {
    static REPS: std::cell::RefCell<Option<Vec<(String, hd_base::Hash128)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Each root instance's final `callee_reps`, by its item's description,
/// of every collection `run` makes on this thread: what a code key holds
/// besides the instance's own TIR, for tests of what an edit invalidates.
pub fn capture_reps<R>(run: impl FnOnce() -> R) -> (R, Vec<(String, hd_base::Hash128)>) {
    struct Restore(Option<Vec<(String, hd_base::Hash128)>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REPS.set(self.0.take());
        }
    }
    let restore = Restore(REPS.replace(Some(Vec::new())));
    let result = run();
    let reps = REPS.replace(None).unwrap_or_default();
    drop(restore);
    (result, reps)
}

pub(crate) fn reps_wanted() -> bool {
    REPS.with(|r| r.borrow().is_some())
}

pub(crate) fn note_reps(name: String, reps: hd_base::Hash128) {
    REPS.with(|r| {
        if let Some(all) = r.borrow_mut().as_mut() {
            all.push((name, reps));
        }
    });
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

pub fn flag_work(rows: usize, equalities: usize) {
    fact_work(|w| {
        w.flag_rows += rows as u64;
        w.flag_equalities += equalities as u64;
    });
}

/// Shared expansion budget, including attempts which did not fit.
pub fn unroll_work(budget: usize, left: usize) {
    fact_work(|w| {
        w.unroll_budget += budget as u64;
        w.unroll_spent += (budget - left) as u64;
    });
}

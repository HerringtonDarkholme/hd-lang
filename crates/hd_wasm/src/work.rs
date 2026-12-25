//! Opt-in work counters for generated complexity regressions. A normal
//! build leaves these counters disabled; a serial driver run emits on
//! the calling thread, so each test measures on its own.

use std::cell::Cell;

use hd_base::work::{count, tally as add};

thread_local! {
    static EMISSION: Cell<Option<u64>> = const { Cell::new(None) };
    static SHARED_CENSUSES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENTRY_ROOTS: Cell<Option<u64>> = const { Cell::new(None) };
    static CLOSURE_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
    /// The loan facts' key inputs left out on this thread, one bit each by
    /// [`LoanRead`] ([`forget_loan_reads`]).
    static FORGOTTEN_LOANS: Cell<u8> = const { Cell::new(0) };
    static SHIMS_EMITTED: Cell<Option<u64>> = const { Cell::new(None) };
    static BOUNDARY_PLANS: Cell<Option<u64>> = const { Cell::new(None) };
    static GLOBAL_SCANS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts the emit stage's steps on this thread, as its answers say: a unit
/// per instruction, table entry, count or loan it visits
/// (`selfhost/src/emit/emitter.hd`).
pub fn count_emission<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMISSION, run)
}

pub(crate) fn emission(steps: u64) {
    add(&EMISSION, usize::try_from(steps).unwrap_or(usize::MAX));
}

/// Counts the instructions the link scans on this thread to give the
/// program's bindings their addresses (`address_globals`): each distinct
/// body's once for its read roots, and each instance's twice, for its
/// writes and for the bindings it addresses (#3342).
pub fn count_global_scans<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&GLOBAL_SCANS, run)
}

pub(crate) fn global_scans(n: usize) {
    add(&GLOBAL_SCANS, n);
}

/// Counts the count shims the link emits on this thread rather than
/// takes from the unit store (`emit::shims`).
pub fn count_shims_emitted<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SHIMS_EMITTED, run)
}

pub(crate) fn shim_emitted() {
    add(&SHIMS_EMITTED, 1);
}

/// Counts the boundaries the link plans on this thread: one per group of
/// sub-bodies it emits a unit of (`emit::promote::Settle::boundary`).
pub fn count_boundary_plans<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&BOUNDARY_PLANS, run)
}

pub(crate) fn boundary_plan() {
    add(&BOUNDARY_PLANS, 1);
}

/// An input of an instance's stored loan facts (`emit::loan_facts`): its
/// key's, or a program-wide answer it records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoanRead {
    /// The instance's own input, its unit base (`units::Bases::base`).
    Instance,
    /// Whether each top-level binding a place roots at is an object.
    Objects,
    /// The payload types of each trait the instance receives through.
    DynTypes,
    /// What each callee's key resolves to: its sub-body and parameters.
    Callees,
}

impl LoanRead {
    pub const ALL: [Self; 4] = [Self::Instance, Self::Objects, Self::DynTypes, Self::Callees];
}

/// Leaves input `read` out of every loan facts key and record the next
/// links on this thread make, or none with `None`: as if they never held
/// it, so a test sees the stale facts an edit of that input then reuses.
pub fn forget_loan_reads(read: Option<LoanRead>) {
    FORGOTTEN_LOANS.set(read.map_or(0, |r| 1 << r as u8));
}

/// Whether the loan facts on this thread leave out `read`.
pub(crate) fn forgets_loan(read: LoanRead) -> bool {
    FORGOTTEN_LOANS.get() & (1 << read as u8) != 0
}

/// Counts the types whose closure set the emit units' keys make on this
/// thread (`units::closures_in`): one per distinct type for the link,
/// however many instances name it (#3342).
pub fn count_closure_type_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&CLOSURE_TYPE_VISITS, run)
}

pub(crate) fn closure_type_visits(n: u64) {
    add(
        &CLOSURE_TYPE_VISITS,
        usize::try_from(n).unwrap_or(usize::MAX),
    );
}

/// Counts shared-local censuses, independent of the number of cells emitted.
pub fn count_shared_censuses<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SHARED_CENSUSES, run)
}

pub(crate) fn shared_census() {
    add(&SHARED_CENSUSES, 1);
}

/// Counts indexed case items and entry-root membership probes.
pub fn count_entry_roots<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ENTRY_ROOTS, run)
}

/// Records index construction or membership work for entry selection.
pub fn entry_roots(n: usize) {
    add(&ENTRY_ROOTS, n);
}

pub(crate) fn use_facts(n: usize) {
    hd_base::work::add(hd_base::work::Counter::UseFacts, n as u64);
}

pub(crate) fn loan_queries(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LoanQueries, n as u64);
}

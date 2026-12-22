//! Opt-in work counters for generated complexity regressions. A normal
//! build leaves these counters disabled; a serial driver run emits on
//! the calling thread, so each test measures on its own.

use std::cell::Cell;

use hd_base::work::{count, tally as add};

thread_local! {
    static CONTROL: Cell<Option<u64>> = const { Cell::new(None) };
    static USE_FACTS: Cell<Option<u64>> = const { Cell::new(None) };
    static LOAN_QUERIES: Cell<Option<u64>> = const { Cell::new(None) };
    static STATIC_LOOKS: Cell<Option<u64>> = const { Cell::new(None) };
    static LIVENESS: Cell<Option<u64>> = const { Cell::new(None) };
    static ZERO_FACTS: Cell<Option<u64>> = const { Cell::new(None) };
    static INIT_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static MOVED_PATHS: Cell<Option<u64>> = const { Cell::new(None) };
    static EXIT_ROWS: Cell<Option<u64>> = const { Cell::new(None) };
    static SHARED_CENSUSES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENTRY_ROOTS: Cell<Option<u64>> = const { Cell::new(None) };
    static MERGE: Cell<Option<u64>> = const { Cell::new(None) };
    static DROP_PARTS: Cell<Option<u64>> = const { Cell::new(None) };
    static LOOP_VERSIONS: Cell<Option<u64>> = const { Cell::new(None) };
    static EMPTY_LOOPS: Cell<Option<u64>> = const { Cell::new(None) };
    static SWITCHES: Cell<Option<u64>> = const { Cell::new(None) };
    static TAIL_LOOPS: Cell<Option<u64>> = const { Cell::new(None) };
    static BYTE_SEARCHES: Cell<Option<u64>> = const { Cell::new(None) };
    static SHRINK_WRAPS: Cell<Option<u64>> = const { Cell::new(None) };
    static CLOSURE_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
    static LINK_REWRITES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENCODED: Cell<Option<u64>> = const { Cell::new(None) };
    static OBJECT_KEYS: Cell<Option<u64>> = const { Cell::new(None) };
    /// The object key inputs left out on this thread, one bit each by
    /// [`ObjectRead`] ([`forget_object_reads`]).
    static FORGOTTEN: Cell<u8> = const { Cell::new(0) };
    /// The loan facts' key inputs left out on this thread, one bit each by
    /// [`LoanRead`] ([`forget_loan_reads`]).
    static FORGOTTEN_LOANS: Cell<u8> = const { Cell::new(0) };
    static SHIMS_EMITTED: Cell<Option<u64>> = const { Cell::new(None) };
    static BOUNDARY_PLANS: Cell<Option<u64>> = const { Cell::new(None) };
    static GLOBAL_SCANS: Cell<Option<u64>> = const { Cell::new(None) };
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

/// Counts the bodies the link rewrites for its cold calls and drain
/// markers on this thread: only those that hold one (#3342).
pub fn count_link_rewrites<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LINK_REWRITES, run)
}

pub(crate) fn link_rewrite() {
    add(&LINK_REWRITES, 1);
}

/// Counts the instructions the link encodes on this thread: each once,
/// into its function's object (`module::object`, #3342).
pub fn count_encoded<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ENCODED, run)
}

pub(crate) fn encoded(n: usize) {
    add(&ENCODED, n);
}

/// Counts what the link hashes on this thread to key each function's
/// object (`module::objects`, #3342): one per function and one per
/// callee edge, and one per instruction of a body keyed by its code.
pub fn count_object_keys<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&OBJECT_KEYS, run)
}

pub(crate) fn object_keys(n: usize) {
    add(&OBJECT_KEYS, n);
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

/// An input of a function's object key (`module::objects`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectRead {
    /// The stored unit's key a body starts from.
    Unit,
    /// The code of a body a whole-program step of the link rewrote.
    Rewritten,
    /// The callees' keys.
    Callees,
    /// The data symbols a unit's body names, by content.
    Data,
    /// The link's settings.
    Settings,
}

impl ObjectRead {
    pub const ALL: [Self; 5] = [
        Self::Unit,
        Self::Rewritten,
        Self::Callees,
        Self::Data,
        Self::Settings,
    ];
}

/// Leaves input `read` out of every object key the next links on this
/// thread make, or none with `None`: as if the key never held it, so a
/// test sees the stale object an edit of that input then reuses.
pub fn forget_object_reads(read: Option<ObjectRead>) {
    FORGOTTEN.set(read.map_or(0, |r| 1 << r as u8));
}

/// Whether the object keys on this thread leave out `read`.
pub(crate) fn forgets(read: ObjectRead) -> bool {
    FORGOTTEN.get() & (1 << read as u8) != 0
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

/// Counts the loops [`crate::opt::byte_search`] skips ahead 16 bytes at
/// a time on this thread (#2921).
pub fn count_byte_searches<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&BYTE_SEARCHES, run)
}

pub(crate) fn byte_searches(n: usize) {
    add(&BYTE_SEARCHES, n);
}

/// Counts the frames [`crate::opt::shrink_wrap`] moves into the region
/// that uses them on this thread.
pub fn count_shrink_wraps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SHRINK_WRAPS, run)
}

pub(crate) fn shrink_wraps(n: usize) {
    add(&SHRINK_WRAPS, n);
}

/// Counts the work of branching once on equality chains of one integer
/// (#2912) on this thread: each statement and test a chain's or a run's
/// formation visits, and each table entry its branch writes, as well as
/// each entry of an enum switch's table (#3036).
pub fn count_switches<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&SWITCHES, run)
}

pub(crate) fn switches(n: usize) {
    add(&SWITCHES, n);
}

/// Counts the work of turning calls of a function itself into jumps
/// back to its start (#2915, [`crate::tail`]) on this thread: each
/// position a pass over a body visits, and each instruction a way out
/// reads.
pub fn count_tail_loops<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&TAIL_LOOPS, run)
}

pub(crate) fn tail_loops(n: usize) {
    add(&TAIL_LOOPS, n);
}

/// Counts the members of a block that emitting a whole-value `Drop` after
/// partial moves reads on this thread: each member of a block when its
/// index of moved parts is built, and each earlier part of the dropped
/// value ([`crate::emit`]'s `own_drop_rest`).
pub fn count_drop_parts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&DROP_PARTS, run)
}

pub(crate) fn drop_parts(n: usize) {
    add(&DROP_PARTS, n);
}

/// Counts the loops [`crate::opt::bounds`] versions on this thread, one
/// per loop given a checked and a range-proven copy (#2733).
pub fn count_loop_versions<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LOOP_VERSIONS, run)
}

pub(crate) fn loop_versions(n: usize) {
    add(&LOOP_VERSIONS, n);
}

/// Counts the loops [`crate::opt::empty_loops`] deletes on this thread,
/// one per finite loop whose counter nothing reads after it (#2733).
pub fn count_empty_loops<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EMPTY_LOOPS, run)
}

pub(crate) fn empty_loops(n: usize) {
    add(&EMPTY_LOOPS, n);
}

/// Counts the link's merge of its emitted units on this thread: one per
/// entry of a unit's tables interned, per static request placed and per
/// instruction renumbered (#2423).
pub fn count_merge<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&MERGE, run)
}

pub(crate) fn merge(n: usize) {
    add(&MERGE, n);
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

/// Counts control continuations, target-index operations and branch-shape
/// census/compaction visits on this thread.
pub fn count_control<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&CONTROL, run)
}

/// Counts the work the emitter spends on its per-value use facts while
/// `run` runs on this thread: one per instruction a body's fact pass
/// visits, and one per query of the facts ([`crate::emit`]'s
/// `lazy_borrow`).
pub fn count_use_facts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&USE_FACTS, run)
}

/// Counts immutable-body loan census visits, actual local uses, and
/// call argument query/index work on this thread.
pub fn count_loan_queries<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LOAN_QUERIES, run)
}

/// Counts the instructions the static-value proof reads on this thread:
/// a function's body once per look at it ([`crate::opt::static_values`]).
pub fn count_static_looks<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&STATIC_LOOKS, run)
}

pub(crate) fn static_looks(n: usize) {
    add(&STATIC_LOOKS, n);
}

/// Counts the liveness and local coalescing work on this thread: each
/// instruction a rewrite sweep visits, each basic block a liveness pass
/// makes and each node of its persistent sets, and each local, loop and
/// class heap step of the coalescing scan
/// ([`crate::opt::coalesce`]).
pub fn count_liveness<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&LIVENESS, run)
}

pub(crate) fn liveness(n: usize) {
    add(&LIVENESS, n);
}

/// Counts rule 11's zero-fact work on this thread: each node of its
/// persistent sets asked for, made or found, and each node a meet visits.
pub fn count_zero_facts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&ZERO_FACTS, run)
}

pub(crate) fn zero_facts(n: usize) {
    add(&ZERO_FACTS, n);
}

/// Counts the init keys the constants pass reads on this thread: each
/// key the caller or an entry helper names, put in its set once, and each
/// function's one probe of that set ([`crate::opt::constants`]).
pub fn count_init_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&INIT_PROBES, run)
}

pub(crate) fn init_probes(n: usize) {
    add(&INIT_PROBES, n);
}

/// Counts the work of open drops on this thread: each part an elaborated
/// drop releases (`hd_tir::own::elaborate`), as a release of a local with
/// moved fields does.
pub fn count_moved_paths<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&MOVED_PATHS, run)
}

pub(crate) fn moved_paths(n: usize) {
    add(&MOVED_PATHS, n);
}

/// Counts the exit-set rows on this thread: each row a body's census
/// indexes, and each row an emitted function's exit release visits
/// ([`crate::emit`]'s `release_all`).
pub fn count_exit_rows<R>(run: impl FnOnce() -> R) -> (R, u64) {
    count(&EXIT_ROWS, run)
}

pub(crate) fn exit_rows(n: usize) {
    add(&EXIT_ROWS, n);
}

/// Adds `n` to the count, when one is being taken.
pub(crate) fn use_facts(n: usize) {
    hd_base::work::add(hd_base::work::Counter::UseFacts, n as u64);
    add(&USE_FACTS, n);
}

pub(crate) fn loan_queries(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LoanQueries, n as u64);
    add(&LOAN_QUERIES, n);
}

pub(crate) fn control(n: usize) {
    hd_base::work::add(hd_base::work::Counter::Control, n as u64);
    add(&CONTROL, n);
}

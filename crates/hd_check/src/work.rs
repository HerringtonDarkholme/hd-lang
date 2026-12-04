//! Opt-in work counters for generated complexity regressions. Normal
//! checks do not allocate a table. A serial driver run stays on the
//! calling thread, so each test can measure independently.

use std::cell::{Cell, RefCell};

use hd_base::{DefId, HashMap, NodeIdx};

/// Actual entries into a body, including speculative passes which were
/// subsequently rolled back. Active depth counts registered item checks,
/// not the lexical nesting of closures inside one such check.
pub struct BodyChecks {
    pub owner: String,
    pub at: NodeIdx,
    pub checks: usize,
    /// Fuel charged to item checks, including speculative passes.
    pub fuel_spent: u64,
    pub max_active_depth: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Local,
    Item,
}

struct Measurement {
    kind: Kind,
    counts: HashMap<(DefId, NodeIdx), BodyChecks>,
}

thread_local! {
    static CHECKS: RefCell<Option<Measurement>> = const { RefCell::new(None) };
}

struct Restore(Option<Measurement>);

impl Drop for Restore {
    fn drop(&mut self) {
        CHECKS.with(|sink| {
            sink.replace(self.0.take());
        });
    }
}

fn count<R>(kind: Kind, run: impl FnOnce() -> R) -> (R, Vec<BodyChecks>) {
    let previous = CHECKS.with(|sink| {
        sink.replace(Some(Measurement {
            kind,
            counts: HashMap::default(),
        }))
    });
    let restore = Restore(previous);
    let result = run();
    let counts = CHECKS.with(|sink| {
        sink.take()
            .map(|m| m.counts.into_values().collect())
            .unwrap_or_default()
    });
    drop(restore);
    (result, counts)
}

/// Count actual local-body checking work performed by `run` on this
/// thread. Use the driver's serial executor to measure a whole build.
pub fn count_local_body_checks<R>(run: impl FnOnce() -> R) -> (R, Vec<BodyChecks>) {
    count(Kind::Local, run)
}

/// Count actual named-item body checks and their maximum active depth.
/// Use the driver's serial executor to measure a whole build.
pub fn count_item_body_checks<R>(run: impl FnOnce() -> R) -> (R, Vec<BodyChecks>) {
    count(Kind::Item, run)
}

fn body(
    cx: &crate::body::BodyCx<'_>,
    owner: DefId,
    at: NodeIdx,
    kind: Kind,
    fuel_spent: impl FnOnce() -> u64,
) {
    CHECKS.with(|sink| {
        if let Some(m) = &mut *sink.borrow_mut()
            && m.kind == kind
        {
            let depth = if kind == Kind::Item {
                cx.results.borrow().active_depth()
            } else {
                0
            };
            let entry = m.counts.entry((owner, at)).or_insert_with(|| BodyChecks {
                owner: cx.names.path(owner),
                at,
                checks: 0,
                fuel_spent: 0,
                max_active_depth: 0,
            });
            entry.checks += 1;
            entry.fuel_spent += fuel_spent();
            entry.max_active_depth = entry.max_active_depth.max(depth);
        }
    });
}

pub(crate) fn local_body(ck: &crate::body::Ck<'_, '_>, at: NodeIdx) {
    hd_base::work::add(hd_base::work::Counter::LocalBodyChecks, 1);
    body(ck.cx, ck.gen_owner, at, Kind::Local, || 0);
}

pub(crate) fn item_body(
    cx: &crate::body::BodyCx<'_>,
    owner: DefId,
    at: NodeIdx,
    fuel_spent: impl FnOnce() -> u64,
) {
    hd_base::work::add(hd_base::work::Counter::ItemBodyChecks, 1);
    body(cx, owner, at, Kind::Item, fuel_spent);
}

thread_local! {
    static CLAUSES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the clauses `run` adds to parameter environments on this thread,
/// the bounds' own and those their projections add on demand. Use the
/// driver's serial executor to measure a whole build.
pub fn count_env_clauses<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = CLAUSES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = CLAUSES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One clause added to a parameter environment.
pub(crate) fn env_clause() {
    hd_base::work::add(hd_base::work::Counter::EnvClauses, 1);
    CLAUSES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static FN_INPUT_TRACES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the parts the trace of function values' written input
/// lifetimes visits on this thread (`fn.type.lifetime.call.written`,
/// `fn.type.lifetime.input`).
pub fn count_fn_input_traces<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = FN_INPUT_TRACES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = FN_INPUT_TRACES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One part traced.
pub(crate) fn fn_input_trace() {
    FN_INPUT_TRACES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static JOINS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the least-common-type work `run` does on this thread: one per
/// value a site joins, and one per earlier value of the site that a join
/// compares again (`crate::join`). Use the driver's serial executor to
/// measure a whole build.
pub fn count_join_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = JOINS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = JOINS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of least-common-type work.
pub(crate) fn join_work(n: usize) {
    hd_base::work::add(hd_base::work::Counter::JoinWork, n as u64);
    JOINS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static HEADER_TYPES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the types the header check walks on this thread (one per type
/// it checks, not per memo hit). Use the driver's serial executor to
/// measure a whole build.
pub fn count_header_types<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = HEADER_TYPES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = HEADER_TYPES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One type the header check walks.
pub(crate) fn header_type() {
    hd_base::work::add(hd_base::work::Counter::HeaderTypes, 1);
    HEADER_TYPES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static ALIAS_USES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the bounded alias uses the header check asks the bounds of on
/// this thread ([`hd_resolve::AliasUse`]), one per distinct use of an
/// item. Use the driver's serial executor to measure a whole build.
pub fn count_alias_uses<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = ALIAS_USES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = ALIAS_USES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One bounded alias use the header check asks the bounds of.
pub(crate) fn alias_use() {
    ALIAS_USES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static LAYOUT_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the types the dependent-result checks' slot layout walk enters
/// on this thread (`crate::dep_results::Layout::walk`), one per entry,
/// not per part it skips. Use the driver's serial executor to measure a
/// whole build.
pub fn count_layout_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = LAYOUT_STEPS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LAYOUT_STEPS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One type the slot layout walk enters.
pub(crate) fn layout_step() {
    LAYOUT_STEPS.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static SLOT_COUNTS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the types the origin-slot limit's count enters on this thread
/// (`crate::dep_results::SlotCounts`), one per distinct type it counts,
/// and the distinct parts each walk for the projections and parameters a
/// type holds enters (`crate::dep_results::own_proj`, `wholes`,
/// `bare_parts`, `proj_holds`).
pub fn count_slot_counts<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SLOT_COUNTS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SLOT_COUNTS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One type the origin-slot count, or a projection or parameter walk, enters.
pub(crate) fn slot_count_step() {
    SLOT_COUNTS.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static HELD_TYPES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the types the value rule's walks enter on this thread
/// (`crate::value::InlineDecls`), one per entry, not per memo hit. Use the
/// driver's serial executor to measure a whole build.
pub fn count_held_types<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = HELD_TYPES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = HELD_TYPES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One type a value rule walk enters.
pub(crate) fn held_type() {
    hd_base::work::add(hd_base::work::Counter::HeldTypes, 1);
    HELD_TYPES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static DECISION_ROWS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the matrix rows the match decision trees `run` builds look at
/// on this thread (`crate::pat`, `Ck::tree`): the rows each step settles,
/// partitions or splits. Use the driver's serial executor to measure a
/// whole build.
pub fn count_decision_rows<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = DECISION_ROWS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = DECISION_ROWS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` rows a decision step looks at.
pub(crate) fn decision_rows(n: usize) {
    hd_base::work::add(hd_base::work::Counter::DecisionRows, n as u64);
    DECISION_ROWS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static SCAN_WORK: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the steps `run` takes on this thread through the checker's
/// declaration scans that an index or memo bounds: the heads an enum
/// tagging pass indexes and reads (`crate::facts`), the member types a
/// copy query walks (`crate::moves`), the fields a struct's field index
/// holds and a literal or field read visits (`crate::expr`), a row's
/// key index and its probes (`crate::rows`), a trait method lookup's
/// probes and the input types constraining const slots (`crate::call`),
/// the impl methods a call's initialization
/// facts reach (`crate::init`), the function and dispatch summaries
/// cycle initialization scans (`crate::stages`), the nodes of a scope path
/// (`crate::dep_results`), the type nodes an opaque-bound walk pops
/// (`Ck::add_opaque_bounds`), and the body scans and per-argument windows
/// of a call's exclusivity check (`dep_results::constraints::exclusive`). Use the driver's serial executor to measure a
/// whole build.
pub fn count_scan_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SCAN_WORK.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SCAN_WORK.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` steps of a bounded declaration scan.
pub(crate) fn scan_work(n: usize) {
    SCAN_WORK.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static LOAN_PAIRS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the (access, site) pairs the loan-conflict check
/// (`ref.excl.shared`, `ref.excl.mut`) visits on this thread: for each
/// access, the sites its index offers. Use the driver's serial executor to
/// measure a whole build.
pub fn count_loan_pairs<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = LOAN_PAIRS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LOAN_PAIRS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` sites offered to one access.
pub(crate) fn loan_pairs(n: usize) {
    LOAN_PAIRS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static SOLVE: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the omitted-row solving work `run` does on this thread
/// (`crate::results`): one per waiting row and per edge a settle visits.
/// Use the driver's serial executor to measure a whole build.
pub fn count_solve_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SOLVE.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SOLVE.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of omitted-row solving work.
pub(crate) fn solve_work(n: usize) {
    hd_base::work::add(hd_base::work::Counter::SolveWork, n as u64);
    SOLVE.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static LOCAL_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the local-set work `run` does on this thread (`crate::body::LocalSet`):
/// one per membership question or add, and one per entry a checkpoint drops.
pub fn count_local_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = LOCAL_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LOCAL_PROBES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of local-set work.
pub(crate) fn local_probes(n: usize) {
    hd_base::work::add(hd_base::work::Counter::LocalProbes, n as u64);
    LOCAL_PROBES.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static PLAN_EDGES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the edges of the omitted-result plans built on this thread
/// (`crate::results`): one per callable or name node a body refers to,
/// and one per callable a shared name joins. Use the driver's serial
/// executor to measure a whole build.
pub fn count_plan_edges<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = PLAN_EDGES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = PLAN_EDGES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` plan edges.
pub(crate) fn plan_edges(n: usize) {
    PLAN_EDGES.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static TRAIT_LOOKUP: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the work of finding the traits a method call can use on this
/// thread ([`crate::TraitsInScope`]): one per binding, trait method and
/// local trait indexed, one per trait a call looks at, and one per
/// inherent method a call's receiver is tried against.
pub fn count_trait_lookup_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = TRAIT_LOOKUP.with(|c| c.replace(Some(0)));
    let result = run();
    let n = TRAIT_LOOKUP.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of trait lookup work.
pub(crate) fn trait_lookup(n: u64) {
    hd_base::work::add(hd_base::work::Counter::TraitLookup, n);
    TRAIT_LOOKUP.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n));
        }
    });
}

thread_local! {
    static GLOBAL_MUTABILITY: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count entries visited or indexed by global mutability questions on
/// this thread. Use the driver's serial executor for a whole build.
pub fn count_global_mutability_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = GLOBAL_MUTABILITY.with(|c| c.replace(Some(0)));
    let result = run();
    let n = GLOBAL_MUTABILITY.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One entry visited or probed by a global mutability question.
pub(crate) fn global_mutability_probe() {
    GLOBAL_MUTABILITY.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static LOAN_WORDS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the loan-set words the region solver writes and its readers read
/// on this thread (`crate::regions`): each set it builds, each set it
/// passes along an edge, and each solved set a reader iterates or probes.
/// Use the driver's serial executor to measure a whole build.
pub fn count_loan_words<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = LOAN_WORDS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LOAN_WORDS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` loan-set words read or written.
pub(crate) fn loan_words(n: usize) {
    LOAN_WORDS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static SHARED_VARIANT_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the variant records an enum's shared-data check indexes and
/// looks up on this thread (`data.shared.per-variant`): one per variant
/// indexed and one per syntax variant looked up.
pub fn count_shared_variant_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SHARED_VARIANT_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SHARED_VARIANT_PROBES
        .with(|c| c.replace(previous))
        .unwrap_or(0);
    (result, n)
}

/// One variant indexed or looked up.
pub(crate) fn shared_variant_probe() {
    SHARED_VARIANT_PROBES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

#[cfg(feature = "testing")]
#[path = "../tests/support/method_context_work.rs"]
mod method_context_work;
#[cfg(feature = "testing")]
pub use method_context_work::count_method_context_steps;
#[cfg(feature = "testing")]
pub(crate) use method_context_work::method_context_step;
#[cfg(not(feature = "testing"))]
#[inline]
pub(crate) fn method_context_step() {}

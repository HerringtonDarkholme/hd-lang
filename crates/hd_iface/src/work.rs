//! Opt-in work counters for generated complexity regressions, as
//! `hd_check::work`. Normal runs keep no count. A serial driver run stays
//! on the calling thread, so each test measures independently.
//!
//! They count what the checker asks of declarations. The resolver's own
//! steps are counted in hd (`Names.work`, `selfhost/src/resolve/unit.hd`).

use std::cell::Cell;

thread_local! {
    static LOCAL_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENCLOSING: Cell<Option<u64>> = const { Cell::new(None) };
    static HINT: Cell<Option<u64>> = const { Cell::new(None) };
    static DERIVE_WORK: Cell<Option<u64>> = const { Cell::new(None) };
    static DECLARATION_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
    static CONST_NODES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// One probe into a generic scope.
pub(crate) fn scope_probe() {
    hd_base::work::add(hd_base::work::Counter::ScopeProbes, 1);
}

/// Count the lookups into a module's block-local declarations on this
/// thread ([`crate::Locals`]): one per name, byte or item asked about,
/// however many locals the module declares.
pub fn count_local_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&LOCAL_PROBES, run)
}

/// One lookup into a module's locals.
pub(crate) fn local_probe() {
    hd_base::work::tally(&LOCAL_PROBES, 1);
}

/// Count the work of the checker's enclosing-parameter index on this
/// thread ([`crate::EnclosingParams`]): one per parameter name indexed,
/// and one per question.
pub fn count_enclosing_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&ENCLOSING, run)
}

/// `n` units of enclosing-parameter work.
pub(crate) fn enclosing_names(n: usize) {
    hd_base::work::tally(&ENCLOSING, n);
}

/// Count the work of std import hints on this thread
/// ([`crate::iface::ImportIndex`]): one per export indexed, one per
/// interface asked, and one per export of the asked name.
pub fn count_hint_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&HINT, run)
}

/// `n` units of import-hint work.
pub(crate) fn hint_work(n: usize) {
    hd_base::work::tally(&HINT, n);
}

/// Count the work of finding what each derivation needs on this thread:
/// one per head or item indexed, one per lookup of a derivation's heads,
/// template or target (`template_of`, `derive_span`, the driver's
/// derivation pass). Use the driver's serial executor to measure a whole
/// build.
pub fn count_derive_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&DERIVE_WORK, run)
}

/// `n` units of derivation lookup work; public for the driver's
/// derivation pass.
pub fn derive_work(n: usize) {
    hd_base::work::add(hd_base::work::Counter::DeriveWork, n as u64);
    hd_base::work::tally(&DERIVE_WORK, n);
}

/// Count the type nodes the declaration walks visit on this thread: the
/// variance walk of fields and signatures ([`crate::variance::walk`]) and
/// the implementation-head and derive searches (`lower::ty_any`); one per
/// distinct (type, polarity) or type a walk enters. Use the driver's
/// serial executor to measure a whole build.
pub fn count_declaration_type_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&DECLARATION_TYPE_VISITS, run)
}

/// One type node a declaration walk visits.
pub(crate) fn declaration_type_visit() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
    hd_base::work::tally(&DECLARATION_TYPE_VISITS, 1);
}

/// Count the expression nodes const evaluation reads on this thread
/// ([`crate::const_eval`]): one per node evaluated or asked its type. Use
/// the driver's serial executor to measure a whole build.
pub fn count_const_nodes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    hd_base::work::count(&CONST_NODES, run)
}

/// One node read by const evaluation.
pub(crate) fn const_node() {
    hd_base::work::tally(&CONST_NODES, 1);
}

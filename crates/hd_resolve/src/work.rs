//! Opt-in work counters for generated complexity regressions, as
//! `hd_check::work`. Normal runs keep no count. A serial driver run stays
//! on the calling thread, so each test measures independently.

use std::cell::Cell;

thread_local! {
    static SCOPE_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static OUTER_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static ITEM_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
    static ENCLOSING_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the probes header lowering makes into a generic scope on this
/// thread ([`crate::generic_scope::Scoped`]): one per name or type looked
/// up, however many parameters are in scope. Use the driver's serial
/// executor to measure a whole build.
pub fn count_scope_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SCOPE_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SCOPE_PROBES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One probe into a generic scope.
pub(crate) fn scope_probe() {
    hd_base::work::add(hd_base::work::Counter::ScopeProbes, 1);
    SCOPE_PROBES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

/// Count the work of finding a name among the parameters around a local
/// declaration on this thread: one per name hashed, and one per lookup.
/// Use the driver's serial executor to measure a whole build.
pub fn count_outer_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = OUTER_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = OUTER_PROBES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

fn add_outer(n: usize) {
    hd_base::work::add(hd_base::work::Counter::OuterProbes, n as u64);
    OUTER_PROBES.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

/// `n` enclosing parameter names hashed for one local declaration.
pub(crate) fn outer_names(n: usize) {
    add_outer(n);
}

/// One lookup of a name among them.
pub(crate) fn outer_probe() {
    add_outer(1);
}

thread_local! {
    static LOCAL_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the lookups into a module's block-local declarations on this
/// thread ([`crate::Locals`]): one per name, byte or item asked about,
/// however many locals the module declares.
pub fn count_local_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = LOCAL_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = LOCAL_PROBES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One lookup into a module's locals.
pub(crate) fn local_probe() {
    LOCAL_PROBES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static ENCLOSING: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the work of the checker's enclosing-parameter index on this
/// thread ([`crate::EnclosingParams`]): one per parameter name indexed,
/// and one per question.
pub fn count_enclosing_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = ENCLOSING.with(|c| c.replace(Some(0)));
    let result = run();
    let n = ENCLOSING.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of enclosing-parameter work.
pub(crate) fn enclosing_names(n: u64) {
    ENCLOSING.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n));
        }
    });
}

thread_local! {
    static HINT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the work of std import hints on this thread
/// ([`crate::iface::ImportIndex`]): one per export indexed, one per
/// interface asked, and one per export of the asked name.
pub fn count_hint_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = HINT.with(|c| c.replace(Some(0)));
    let result = run();
    let n = HINT.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of import-hint work.
pub(crate) fn hint_work(n: u64) {
    HINT.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n));
        }
    });
}

/// Count the work of matching the unit's implementations with their
/// traits on this thread: one per item looked up by `DefId`, and one per
/// implementation method checked against its trait's names. Use the
/// driver's serial executor to measure a whole build.
pub fn count_item_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = ITEM_PROBES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = ITEM_PROBES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` steps of matching implementations with their traits.
pub(crate) fn item_probes(n: usize) {
    ITEM_PROBES.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

/// One item looked up by `DefId`.
pub(crate) fn item_probe() {
    item_probes(1);
}

/// Count the work of finding the declarations around each local
/// declaration on this thread: one per node of the module walk that
/// indexes them, and one per enclosing generic list read back. Use the
/// driver's serial executor to measure a whole build.
pub fn count_enclosing_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = ENCLOSING_STEPS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = ENCLOSING_STEPS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One step of finding the declarations around a local declaration.
pub(crate) fn enclosing_step() {
    ENCLOSING_STEPS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + 1));
        }
    });
}

thread_local! {
    static MEMBER_PAIRS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the work of checking that inherent members of one name do not
/// clash on this thread: one per member, one per earlier member it is
/// compared with, and one per item indexed for numeric families. Use the
/// driver's serial executor to measure a whole build.
pub fn count_member_pairs<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = MEMBER_PAIRS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = MEMBER_PAIRS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of inherent member comparison.
pub(crate) fn member_pairs(n: u64) {
    hd_base::work::add(hd_base::work::Counter::MemberPairs, n);
    MEMBER_PAIRS.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n));
        }
    });
}

thread_local! {
    static DERIVE_WORK: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the work of finding what each derivation needs on this thread:
/// one per head or item indexed, one per lookup of a derivation's heads,
/// template or target (`template_of`, `derive_span`, the driver's
/// derivation pass). Use the driver's serial executor to measure a whole
/// build.
pub fn count_derive_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = DERIVE_WORK.with(|c| c.replace(Some(0)));
    let result = run();
    let n = DERIVE_WORK.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// `n` units of derivation lookup work; public for the driver's
/// derivation pass.
pub fn derive_work(n: usize) {
    hd_base::work::add(hd_base::work::Counter::DeriveWork, n as u64);
    DERIVE_WORK.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
}

thread_local! {
    static SLOT_PATH_NODES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the type nodes folded along slot paths on this thread: whether
/// an alias keeps its parameters in order (`ref.lifetime.alias-in-order`),
/// where a lifetime alias places its slots, and the borrowing opaque types
/// of a result; one per distinct node of each type asked. Use the driver's
/// serial executor to measure a whole build.
pub fn count_slot_path_nodes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SLOT_PATH_NODES.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SLOT_PATH_NODES.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One type node folded along slot paths.
pub(crate) fn slot_path_node() {
    hd_base::work::add(hd_base::work::Counter::SlotPathNodes, 1);
    SLOT_PATH_NODES.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static DECLARATION_TYPE_VISITS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the type nodes the declaration walks visit on this thread: the
/// variance walk of fields and signatures ([`crate::variance::walk`]) and
/// the implementation-head and derive searches (`lower::ty_any`); one per
/// distinct (type, polarity) or type a walk enters. Use the driver's
/// serial executor to measure a whole build.
pub fn count_declaration_type_visits<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = DECLARATION_TYPE_VISITS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = DECLARATION_TYPE_VISITS
        .with(|c| c.replace(previous))
        .unwrap_or(0);
    (result, n)
}

/// One type node a declaration walk visits.
pub(crate) fn declaration_type_visit() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
    DECLARATION_TYPE_VISITS.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static OPAQUE_ARGUMENTS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count declared non-lifetime parameter slots materialized for opaque
/// identities on this thread. The implicit Self adds fixed work per list.
pub fn count_opaque_arguments<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = OPAQUE_ARGUMENTS.with(|c| c.replace(Some(0)));
    let result = run();
    let count = OPAQUE_ARGUMENTS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, count)
}

pub(crate) fn opaque_argument() {
    OPAQUE_ARGUMENTS.with(|c| {
        if let Some(count) = c.get() {
            c.set(Some(count + 1));
        }
    });
}

thread_local! {
    static EMBED_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the steps of the embedding checks on this thread
/// (`data.embed.depth`, `data.embed.depth.self`): one per struct entered by the
/// component walk, the depth walk or the cycle path search, and one per
/// embedded field they read. Use the driver's serial executor to measure a
/// whole build.
pub fn count_embed_steps<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = EMBED_STEPS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = EMBED_STEPS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One step of an embedding check.
pub(crate) fn embed_step() {
    EMBED_STEPS.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

thread_local! {
    static SCOPE_BUILDS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the module scopes built on this thread over a unit's own heads
/// (`scope_of` without a frozen interface): one per module per cold
/// build, shared by its interface and its `HeaderCheck` (#2626). Use the
/// driver's serial executor to measure a whole build.
pub fn count_scope_builds<R>(run: impl FnOnce() -> R) -> (R, u64) {
    let previous = SCOPE_BUILDS.with(|c| c.replace(Some(0)));
    let result = run();
    let n = SCOPE_BUILDS.with(|c| c.replace(previous)).unwrap_or(0);
    (result, n)
}

/// One module scope built over its unit's heads.
pub(crate) fn scope_build() {
    SCOPE_BUILDS.with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n + 1));
        }
    });
}

//! Checks `tests/unit` arms inside a build (feature `testing`). A test
//! arms them on its thread; a build it starts takes them into its `Run`
//! ([`armed`]), so every thread the build's passes run on reads the same
//! state: a walk or an ownership pass may run on a pool thread
//! (`hd_sched::par_map`), which the arming thread's locals never reach.
//! What a check counts is the build's (`Counters`); an unarmed build pays
//! one flag read per hook.
//!
//! - `verify_stored`: a body taken from the store passes the owned
//!   verifier in any build ([`verify_stored_bodies`],
//!   `Counters::stored_verified`), as it does in a verifying one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hd_mono::ProgramEnv;
use hd_tir::ir::Body;

use super::{ProgramTables, Run, lock};

/// The checks armed on one test thread, shared with each build it starts.
#[derive(Default)]
pub(crate) struct Armed {
    hide_guards: AtomicBool,
    verify_stored: AtomicBool,
    call_effects: AtomicBool,
    calls: Mutex<Vec<CallEffect>>,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
    wire_reasons: AtomicBool,
    reworded: Mutex<Vec<String>>,
    link_layouts: AtomicBool,
    relaid: Mutex<Vec<String>>,
    /// The read kinds left out of every record, one bit each by wire
    /// order ([`forget_reads`]).
    forget: std::sync::atomic::AtomicU16,
}

thread_local! {
    static ARMED: Arc<Armed> = Arc::default();
}

/// This thread's armed checks, for a run it starts (`Run::armed`).
pub(crate) fn armed() -> Arc<Armed> {
    ARMED.with(Arc::clone)
}

/// Check the byte round trip in the reading run, which supplies the
/// actual type arguments for each instance from its key.
pub(super) fn verify_wire(run: &Run<'_>, body: &Body, args: hd_types::TyList, wire: &[u8]) {
    if run.armed.verify_stored.load(Ordering::Relaxed) {
        let (again, _) = hd_tir::wire::write_body_knowing(
            body,
            &run.pool,
            &run.paths,
            &run.syms,
            run.pool.list_items(args),
        )
        // ruled out: this exact body just decoded from a successfully stored wire.
        .expect("encodes");
        assert_eq!(wire, again.as_slice(), "{}", run.names().path(body.item));
    }
}

/// Whether a build verifies each body it takes from the store
/// (`Run::take_stored`) though it verifies no other, as
/// [`verify_stored_bodies`] armed it; then, that the body is in the form
/// the store keeps, and its metadata checks.
pub(crate) fn verify_stored(run: &Run<'_>, p: &ProgramTables, body: &Body) -> bool {
    if !run.armed.verify_stored.load(Ordering::Relaxed) {
        return false;
    }
    // Both concrete instances and generic templates have an elaborated
    // cache form. Only a generic owner may keep an unmarked template;
    // verify_owned still checks invariant 24 for each marked instance.
    let template = !body.instance
        && run.with_env(p, |env| {
            let owner = ProgramEnv::generics_owner(env, body.item);
            !ProgramEnv::generic_rows(env, owner).is_empty()
        });
    assert!(
        body.phase == hd_tir::ir::Phase::Elaborated && (body.instance || template),
        "stored `{}`: {:?}, instance {}",
        run.names().path(body.item),
        body.phase,
        body.instance
    );
    true
}

/// Whether owning a component on a task leaves the assumptions it found
/// and this thread's owning flag as they were, when it ends and when it
/// panics (#3296), and whether a task of its own, as a nested walk's
/// `Env` has, starts with none: the outer component's remaining members
/// are owned under the same assumptions.
#[must_use]
pub fn nested_owning_keeps_assumptions() -> bool {
    use super::{OWNING, OwnTask, Owning};
    let member = (hd_base::DefId::from_raw(7), hd_types::TyList::EMPTY);
    let task = OwnTask::default();
    let outer = Owning::enter(&task);
    task.assume_member(member, 0b101);
    let nested = OwnTask::default();
    let inner = Owning::enter(&nested);
    let inner_fresh = nested.assumed(member).is_none() && OWNING.get();
    nested.assume_member(member, 1);
    drop(inner);
    let after_inner = task.assumed(member) == Some(0b101) && OWNING.get();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _inner = Owning::enter(&task);
        task.assume_member(member, 2);
        panic!("a nested component's passes stop");
    }))
    .is_err();
    let after_panic = task.assumed(member) == Some(0b101) && OWNING.get();
    drop(outer);
    let after_outer = !OWNING.get() && task.assumed(member).is_none();
    inner_fresh && after_inner && unwound && after_panic && after_outer
}

pub use super::reuse::Kind as ReadKind;

/// Simulate removing the guard intrinsic without editing any caller.
pub fn hide_thread_guards(hide: bool) {
    ARMED.with(|a| a.hide_guards.store(hide, Ordering::Relaxed));
}

pub(crate) fn hide_guards(run: &Run<'_>) -> bool {
    run.armed.hide_guards.load(Ordering::Relaxed)
}

/// Leaves the read kinds `kinds` out of every record the next builds on
/// this thread store: as if each read of them went
/// unrecorded. A build that rechecks its cache hits then finds the
/// stale reuse an edit to such a read's answer leaves (#3303).
pub fn forget_reads(kinds: &[ReadKind]) {
    let bits = kinds.iter().fold(0, |bits, &k| bits | 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
}

/// Whether a run's records leave out read kind `kind` ([`forget_reads`]).
pub(crate) fn forgets(run: &Run<'_>, kind: ReadKind) -> bool {
    run.armed.forget.load(Ordering::Relaxed) & (1 << (kind as u8)) != 0
}

/// Verifies each body that the next builds on this thread take from the
/// store, which they count (`Counters::stored_verified`).
pub fn verify_stored_bodies() {
    ARMED.with(|a| a.verify_stored.store(true, Ordering::Relaxed));
}

/// A real call's declaration fallback, ownership answer and inliner answer.
#[derive(Debug)]
pub struct CallEffect {
    pub caller: String,
    pub method: String,
    pub operation: Option<hd_base::BuiltinOp>,
    pub declared: bool,
    pub owned: bool,
    pub inliner: bool,
    pub discardable: bool,
}

/// Record calls in the test program's `probe_` functions.
pub fn arm_call_effects() {
    ARMED.with(|a| {
        lock(&a.calls).clear();
        a.call_effects.store(true, Ordering::Relaxed);
    });
}

/// Disarm the observation and take its results before making assertions.
#[must_use]
pub fn take_call_effects() -> Vec<CallEffect> {
    ARMED.with(|a| {
        a.call_effects.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.calls))
    })
}

pub(crate) fn observe_call_effects(env: &super::Env<'_>, body: &Body) {
    let armed = &env.run.armed;
    if !armed.call_effects.load(Ordering::Relaxed) {
        return;
    }
    let origin = env.run.names().path(body.item);
    if !origin
        .rsplit(['.', '/'])
        .next()
        .is_some_and(|s| s.starts_with("probe_"))
    {
        return;
    }
    // Collect outside the observation lock: effect queries can request bodies.
    let calls: Vec<_> = (0..body.len())
        .filter(|&i| body.tags[i] == hd_tir::ir::Tag::Call)
        .filter_map(|i| body.callee(i).map(|callee| (i, callee)))
        .map(|(i, callee)| {
            let callee = env.chosen(&callee);
            let def = match callee {
                hd_tir::ir::Callee::Item { def, .. } => def,
                hd_tir::ir::Callee::TraitMethod { method, .. } => method,
            };
            let effects = hd_tir::own::OwnCx::call_writes(env, &callee);
            CallEffect {
                caller: origin.clone(),
                method: env.run.names().path(def),
                operation: env.builtin(def),
                declared: env.declared_may_write(&callee),
                owned: effects.any(),
                inliner: hd_opt::inline::OptEnv::call_may_write(env, &callee),
                discardable: env.discardable_target(&callee, body, i),
            }
        })
        .collect();
    lock(&armed.calls).extend(calls);
}

/// One instance's lowered price, as the inliner prices a copy of it
/// (`hd_tir::inline::lowered_size` over the backend's `RowCost`), by the
/// name of the Wasm function its body becomes.
#[derive(Debug)]
pub struct Price {
    /// `path#sub`, as the function's entry in the module's names.
    pub name: String,
    /// Its rows' cost, a cold arm's at its call alone.
    pub price: usize,
    /// Every row's cost, cold arms whole: what the function emits.
    pub full: usize,
}

/// Record the price of each instance body the next builds on this thread
/// link, as they hand it to emission.
pub fn arm_prices() {
    ARMED.with(|a| {
        lock(&a.priced).clear();
        a.prices.store(true, Ordering::Relaxed);
    });
}

/// Disarm the observation and take its prices.
#[must_use]
pub fn take_prices() -> Vec<Price> {
    ARMED.with(|a| {
        a.prices.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.priced))
    })
}

/// Records each of `bodies`, a function's name and its final body, when
/// [`arm_prices`] armed the run.
pub(crate) fn observe_prices<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    if !env.run.armed.prices.load(Ordering::Relaxed) {
        return;
    }
    let rows: &dyn hd_tir::inline::RowCost = env;
    let prices: Vec<_> = bodies()
        .into_iter()
        .map(|(name, body)| Price {
            name,
            price: hd_tir::inline::lowered_size(body, usize::MAX, rows).unwrap_or(usize::MAX),
            full: {
                let topo = hd_tir::ir::Topology::new(body);
                (0..body.len())
                    .map(|i| rows.row(body, i, topo.label_of[i] != hd_tir::ir::NONE))
                    .sum()
            },
        })
        .collect();
    lock(&env.run.armed.priced).extend(prices);
}

/// Check, for each instance body the next builds on this thread link,
/// that its copies' reasons (`hd_tir::own::copy_reasons`) are those of its
/// wire form, whose records the store compacts and renumbers: a reason
/// read from a record's number would differ in a run that takes the body
/// from the store.
pub fn arm_wire_reasons() {
    ARMED.with(|a| {
        lock(&a.reworded).clear();
        a.wire_reasons.store(true, Ordering::Relaxed);
    });
}

/// Disarm the check and take the names of the bodies whose reasons
/// differ in their wire form.
#[must_use]
pub fn take_wire_reasons() -> Vec<String> {
    ARMED.with(|a| {
        a.wire_reasons.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.reworded))
    })
}

/// Records each of `bodies` whose copies' reasons its wire form changes,
/// when [`arm_wire_reasons`] armed the run.
pub(crate) fn observe_wire_reasons<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    if !env.run.armed.wire_reasons.load(Ordering::Relaxed) {
        return;
    }
    let run = env.run;
    let reasons = |body: &Body| {
        let mut out = Vec::new();
        let topo = hd_tir::ir::Topology::new(body);
        hd_tir::own::copy_reasons(body, &topo, env, &mut out);
        out
    };
    let changed: Vec<String> = bodies()
        .into_iter()
        .filter(|(_, body)| {
            let wire = hd_tir::wire::write_body(body, &run.pool, &run.paths, &run.syms)
                .ok()
                .and_then(|bytes| {
                    hd_tir::wire::read_body(&bytes, &run.pool, &run.paths, &run.syms)
                });
            wire.is_none_or(|wire| reasons(&wire) != reasons(body))
        })
        .map(|(name, _)| name)
        .collect();
    lock(&env.run.armed.reworded).extend(changed);
}

/// Check, for each instance body the next builds on this thread link,
/// that pricing it (`hd_tir::inline::lowered_size`) and asking whether
/// each of its values lives in memory (`OptEnv::memory_value`) leave a
/// link's layout cache alone: the inliner asks both on threads that also
/// emit a link's units, whose emission would read what it left there.
pub fn arm_link_layouts() {
    ARMED.with(|a| {
        lock(&a.relaid).clear();
        a.link_layouts.store(true, Ordering::Relaxed);
    });
}

/// Disarm the check and take the names of the bodies whose queries
/// changed the link's cache.
#[must_use]
pub fn take_link_layouts() -> Vec<String> {
    ARMED.with(|a| {
        a.link_layouts.store(false, Ordering::Relaxed);
        std::mem::take(&mut *lock(&a.relaid))
    })
}

/// Asks each of `bodies`' price and its values' memory answers inside a
/// link's layout cache, and records each whose questions changed that
/// cache, when [`arm_link_layouts`] armed the run.
pub(crate) fn observe_link_layouts<'b>(
    env: &super::Env<'_>,
    bodies: impl FnOnce() -> Vec<(String, &'b Body)>,
) {
    use hd_opt::inline::OptEnv;
    if !env.run.armed.link_layouts.load(Ordering::Relaxed) {
        return;
    }
    let rows: &dyn hd_tir::inline::RowCost = env;
    let changed: Vec<String> = hd_layout::cached(|| {
        bodies()
            .into_iter()
            .filter(|(_, body)| {
                let before = hd_layout::cached_answers();
                let _ = hd_tir::inline::lowered_size(body, usize::MAX, rows);
                for &t in &body.ty {
                    let _ = env.memory_value(t);
                }
                hd_layout::cached_answers() != before
            })
            .map(|(name, _)| name)
            .collect()
    });
    lock(&env.run.armed.relaid).extend(changed);
}

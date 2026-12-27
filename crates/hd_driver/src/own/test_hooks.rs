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

use hd_tir::Body;

use super::{ProgramTables, Run, lock};

/// The checks armed on one test thread, shared with each build it starts.
#[derive(Default)]
pub(crate) struct Armed {
    verify_stored: AtomicBool,
    call_effects: AtomicBool,
    calls: Mutex<Vec<CallEffect>>,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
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
        let again = body.stored(run.tables(), run.pool.list_items(args));
        assert!(
            again.is_ok_and(|(again, _)| wire == again.as_slice()),
            "{}",
            run.names().path(body.item)
        );
    }
}

/// Whether a build verifies each body it takes from the store
/// (`Run::verify_taken`) though it verifies no other, as
/// [`verify_stored_bodies`] armed it.
pub(crate) fn verifies_stored(run: &Run<'_>) -> bool {
    run.armed.verify_stored.load(Ordering::Relaxed)
}

/// Checks that `body` is in the form the store keeps, and its metadata.
pub(crate) fn check_stored(run: &Run<'_>, p: &ProgramTables, body: &Body) {
    // Both concrete instances and generic templates have an elaborated
    // cache form. Only a generic owner may keep an unmarked template;
    // verify_owned still checks invariant 24 for each marked instance.
    let template = !body.instance()
        && run.with_env(p, |env| {
            // A default's body or a function's facts use the parameters of
            // the declaration they are members of.
            let owner = if p.items.get(body.item).is_some() {
                body.item
            } else {
                let path = hd_base::PathId::from_raw(body.item.raw());
                hd_base::DefId::from_raw(run.names().paths.parent(path).raw())
            };
            env.is_generic(owner)
        });
    assert!(
        body.elaborated() && (body.instance() || template),
        "stored `{}`: elaborated {}, instance {}",
        run.names().path(body.item),
        body.elaborated(),
        body.instance()
    );
}

pub use super::reads::Kind as ReadKind;

/// Leaves the read kinds `kinds` out of every record the next builds on
/// this thread store: as if each read of them went
/// unrecorded. A build that rechecks its cache hits then finds the
/// stale reuse an edit to such a read's answer leaves (#3303).
pub fn forget_reads(kinds: &[ReadKind]) {
    let bits = kinds.iter().fold(0, |bits, &k| bits | 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
}

/// Whether a run's records leave out the read kind that wire byte `kind` is
/// ([`forget_reads`]).
pub(super) fn forgets(run: &Run<'_>, kind: u8) -> bool {
    run.armed.forget.load(Ordering::Relaxed) >> kind & 1 != 0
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

/// [`observe_call_effects`] of node `n`, whose inlined body no job of a dev
/// build gives.
pub(crate) fn observe_instance(env: &super::Env<'_>, n: super::Node) -> hd_base::StageResult<()> {
    if !env.run.armed.call_effects.load(Ordering::Relaxed) {
        return Ok(());
    }
    let inlined = env.fold_and_inline(n)?;
    inlined.map_or(Ok(()), |made| observe_call_effects(env, &made.body))
}

pub(crate) fn observe_call_effects(env: &super::Env<'_>, body: &Body) -> hd_base::StageResult<()> {
    let armed = &env.run.armed;
    if !armed.call_effects.load(Ordering::Relaxed) {
        return Ok(());
    }
    let origin = env.run.names().path(body.item);
    if !origin
        .rsplit(['.', '/'])
        .next()
        .is_some_and(|s| s.starts_with("probe_"))
    {
        return Ok(());
    }
    // Collect outside the observation lock: effect queries can request bodies.
    let effects = env.call_effects(body)?;
    let calls: Vec<_> = (effects.into_iter())
        .map(
            |(def, [declared, owned, inliner, discardable])| CallEffect {
                caller: origin.clone(),
                method: env.run.names().path(def),
                operation: env.p.items.get(def).and_then(hd_iface::Item::builtin),
                declared,
                owned,
                inliner,
                discardable,
            },
        )
        .collect();
    lock(&armed.calls).extend(calls);
    Ok(())
}

/// One instance's price, as hd's inliner prices the rows of a copy of it
/// (`selfhost/src/program/cost.hd`), by the name of the Wasm function its
/// body becomes.
#[derive(Debug)]
pub struct Price {
    /// `path#sub`, as the function's entry in the module's names.
    pub name: String,
    /// Its rows' cost, cold arms whole: what the function emits.
    pub price: usize,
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

/// What hd prices `body`, whose job no stage refuses.
fn price(env: &super::Env<'_>, body: &Body) -> usize {
    let price = (env.price(body).ok().flatten()).expect("hd prices a body it made");
    usize::try_from(price).expect("a price is a count of instructions")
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
    let prices: Vec<_> = bodies()
        .into_iter()
        .map(|(name, body)| Price {
            name,
            price: price(env, body),
        })
        .collect();
    lock(&env.run.armed.priced).extend(prices);
}

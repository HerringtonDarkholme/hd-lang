//! Checks `tests/unit` arms inside a build (feature `testing`). A test
//! arms them on its thread; a build it starts takes them into its `Run`
//! ([`armed`]), so every thread the build's passes run on reads the same
//! state. What a check counts is the build's (`Counters`); an unarmed build
//! pays one flag read per hook.

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use crate::tir::Body;

use super::{ProgramTables, Run, lock};

/// What a red-green query asks (`selfhost/src/program/red_green.hd`).
/// Public for the test that leaves each kind out of the records
/// (`testing::forget_reads`); the crate does not export it otherwise.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadKind {
    Memory = 0,
    Fields = 1,
    Exclusive = 2,
    Lent = 3,
    ReturnLoan = 4,
    Body = 5,
    Constants = 6,
    Caller = 7,
    Decl = 8,
    BodyDecls = 9,
    LoanGuard = 10,
}

impl ReadKind {
    /// Every kind, in its wire order.
    pub const ALL: [ReadKind; 11] = [
        ReadKind::Memory,
        ReadKind::Fields,
        ReadKind::Exclusive,
        ReadKind::Lent,
        ReadKind::ReturnLoan,
        ReadKind::Body,
        ReadKind::Constants,
        ReadKind::Caller,
        ReadKind::Decl,
        ReadKind::BodyDecls,
        ReadKind::LoanGuard,
    ];
}

/// The checks armed on one test thread, shared with each build it starts.
#[derive(Default)]
pub(crate) struct Armed {
    verify_stored: AtomicBool,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
    /// The read kinds left out of every record, one bit each by wire
    /// order ([`forget_reads`]).
    forget: AtomicU16,
}

thread_local! {
    static ARMED: Arc<Armed> = Arc::default();
}

/// This thread's armed checks, for a run it starts (`Run::armed`).
pub(crate) fn armed() -> Arc<Armed> {
    ARMED.with(Arc::clone)
}

/// Whether a build verifies each body it takes from the store
/// though it verifies no other, as [`verify_stored_bodies`] armed it.
pub(crate) fn verifies_stored(run: &Run<'_>) -> bool {
    run.armed.verify_stored.load(Ordering::Relaxed)
}

/// Bitmask of forgotten [`ReadKind`]s passed into stage `Settings`.
pub(crate) fn forget_bits(run: &Run<'_>) -> u16 {
    run.armed.forget.load(Ordering::Relaxed)
}

/// Checks that `body` is in the form the store keeps, and its metadata.
pub(crate) fn check_stored(run: &Run<'_>, p: &ProgramTables, body: &Body) {
    let template = !body.instance()
        && run.with_env(p, |env| {
            let owner = if p.items.get(body.item).is_some() {
                body.item
            } else {
                let path = hd_base::PathId::from_raw(body.item.raw());
                hd_base::DefId::from_raw(run.paths.parent(path).raw())
            };
            env.is_generic(owner)
        });
    assert!(
        body.elaborated() && (body.instance() || template),
        "stored `{}`: elaborated {}, instance {}",
        run.paths.path(body.item),
        body.elaborated(),
        body.instance()
    );
}

/// Leaves the read kinds `kinds` out of every record the next builds on
/// this thread store: as if each read of them went unrecorded (#3303).
pub fn forget_reads(kinds: &[ReadKind]) {
    let bits = kinds.iter().fold(0, |bits, &k| bits | 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
}

/// Verifies each body that the next builds on this thread take from the
/// store, which they count (`Counters::stored_verified`).
pub fn verify_stored_bodies() {
    ARMED.with(|a| a.verify_stored.store(true, Ordering::Relaxed));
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
    let made = env
        .run_job(
            |w| {
                w.u8(crate::opt_stage::PRICE);
                w.u32(0);
                w.blob(body.bytes());
            },
            |r| Some(r.u64()),
        )
        .ok();
    let Some(crate::opt_stage::Made::Done(price)) = made else {
        panic!("hd prices a body it made");
    };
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

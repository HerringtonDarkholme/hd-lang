//! Checks `tests/unit` arms inside a build (feature `testing`). A test
//! arms them on its thread; a build it starts takes them into its `Run`
//! ([`armed`]), so every thread the build's passes run on reads the same
//! state. What a check counts is the build's (`Counters`); an unarmed build
//! pays one flag read per hook.

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use super::{Run, lock};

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

/// Whether price recording is armed for `run`.
pub(crate) fn prices_armed(run: &Run<'_>) -> bool {
    run.armed.prices.load(Ordering::Relaxed)
}

/// Records priced instance bodies reported by the back-half coordinator.
pub(crate) fn record_prices(run: &Run<'_>, prices: Vec<Price>) {
    if run.armed.prices.load(Ordering::Relaxed) {
        lock(&run.armed.priced).extend(prices);
    }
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

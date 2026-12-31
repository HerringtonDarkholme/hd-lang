//! What `tests/unit` reaches inside the driver: the feature `testing`,
//! which only the crate's own dev-dependency turns on, so a normal build
//! neither compiles nor exports it. The unit tests live outside `src` so
//! that a test build compiles this library once, not again in test mode
//! (`[lib] test = false`).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use hd_base::{NotImplemented, Stage};

pub use crate::host::blobs::with_blob_bytes as with_host_blob_bytes;
pub use crate::host::op as host_op;
pub use crate::host::pool::with_front_spawn_limit;
pub use crate::host::{TestHost, with_host_call_counts};
use crate::lock;
use crate::selfhost::Until;

/// What a red-green query asks (`selfhost/src/program/red_green.hd`).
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

/// One instance's price, as hd's inliner prices the rows of a copy of it
/// (`selfhost/src/program/cost.hd`), by the name of the Wasm function its
/// body becomes.
#[derive(Debug)]
pub struct Price {
    pub name: String,
    pub price: usize,
}

/// Checks armed on one test thread, shared with each build it starts.
#[derive(Default)]
struct Armed {
    verify_stored: AtomicBool,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
    forget: AtomicU16,
    edited: AtomicU8,
}

thread_local! {
    static ARMED: Arc<Armed> = Arc::default();
}

pub(crate) fn verifies_stored() -> bool {
    ARMED.with(|a| a.verify_stored.load(Ordering::Relaxed))
}

pub(crate) fn forget_bits() -> u16 {
    ARMED.with(|a| a.forget.load(Ordering::Relaxed))
}

pub(crate) fn prices_armed() -> bool {
    ARMED.with(|a| a.prices.load(Ordering::Relaxed))
}

pub(crate) fn record_prices(prices: Vec<Price>) {
    ARMED.with(|a| {
        if a.prices.load(Ordering::Relaxed) {
            lock(&a.priced).extend(prices);
        }
    });
}

/// Leaves the read kinds `kinds` out of every record the next builds on
/// this thread store (#3303).
pub fn forget_reads(kinds: &[ReadKind]) {
    let bits = kinds.iter().fold(0, |bits, &k| bits | 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
}

/// A stage as the keys of a run's entries tell it from the others
/// (`crate::toolchains`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyedStage {
    /// The driver or the front stage.
    Front,
    Opt,
    Code,
}

/// Keys the next builds on this thread as another build of `stage` would be,
/// or as this one for `None`.
pub fn edit_stage(stage: Option<KeyedStage>) {
    let tag = stage.map_or(0, |stage| stage as u8 + 1);
    ARMED.with(|a| a.edited.store(tag, Ordering::Relaxed));
}

pub(crate) fn edited_stage() -> Option<Until> {
    match ARMED.with(|a| a.edited.load(Ordering::Relaxed)) {
        1 => Some(Until::Front),
        2 => Some(Until::Opt),
        3 => Some(Until::Code),
        _ => None,
    }
}

/// Verifies each body that the next builds on this thread take from the store.
pub fn verify_stored_bodies() {
    ARMED.with(|a| a.verify_stored.store(true, Ordering::Relaxed));
}

/// Record the price of each instance body the next builds on this thread link.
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

/// Reports the stage stop `e` into `diags`.
pub fn report_stop(
    diags: &mut hd_base::diag::DiagBuf,
    stage: hd_base::Stage,
    e: &hd_base::NotImplemented,
) {
    crate::diagnostics::report_stop(diags, stage, e);
}

/// The cache layout version an entry's header carries.
pub const LAYOUT: u16 = crate::LAYOUT;

/// A validated cache payload over its entry's allocation.
pub struct CacheSection(crate::CacheSection);

impl CacheSection {
    /// The entry allocation the section's bytes stay in.
    #[must_use]
    pub fn backing(&self) -> &std::sync::Arc<[u8]> {
        &self.0.bytes
    }
}

impl AsRef<[u8]> for CacheSection {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// The sections of the cache entry `bytes` stored under `key` by
/// `toolchain`, or none when its header does not match.
#[must_use]
pub fn cache_sections(
    bytes: &std::sync::Arc<[u8]>,
    key: hd_base::Hash128,
    toolchain: hd_base::Hash128,
) -> Option<Vec<CacheSection>> {
    crate::cache_sections(bytes, key, toolchain).map(|s| s.into_iter().map(CacheSection).collect())
}

/// Whether a run verifies its TIR.
#[must_use]
pub const fn verifies_tir(debug: bool, checked: bool, requested: bool) -> bool {
    crate::verifies_tir(debug, checked, requested)
}

/// Test-only probe exercising `selfhost::Session::ended_by` after a front
/// stage failure.
#[must_use]
pub fn probe_session_ended_by(extra_calls: usize) -> Option<(usize, usize)> {
    let session = crate::selfhost::Session::holding(2);
    let first_err = {
        let mut held = session.hold().ok()?;
        held.does(
            b"parse bad 00000000000000000000000000000000".to_vec(),
            &mut |_| Vec::new(),
            |why| NotImplemented::bug(Stage::Parse, format!("probe trap: {why}")),
        )
        .expect_err("expected front trap")
    };
    let mut told = usize::from(session.ended_by(&first_err) == Some(true));
    let mut silenced = 0;
    for _ in 0..extra_calls {
        let err = session.hold().err()?;
        match session.ended_by(&err) {
            Some(true) => told += 1,
            Some(false) => silenced += 1,
            None => {}
        }
    }
    Some((told, silenced))
}

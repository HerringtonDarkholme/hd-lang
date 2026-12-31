//! What `tests/unit` reaches inside the driver: the feature `testing`,
//! which only the crate's own dev-dependency turns on, so a normal build
//! neither compiles nor exports it. The unit tests live outside `src` so
//! that a test build compiles this library once, not again in test mode
//! (`[lib] test = false`).

use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

pub use crate::back::op as back_op;
pub use crate::front::op as front_op;
pub use crate::front::{
    probe_corrupt_leaves, probe_front_request, probe_session_ended_by, with_front_spawn_limit,
};
pub use crate::host::blobs::with_blob_bytes as with_host_blob_bytes;
pub use crate::host::op as host_op;
pub use crate::host::{TestHost, with_host_call_counts};
pub use crate::selfhost::crew_answers;
use crate::{Run, lock};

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
pub(crate) struct Armed {
    verify_stored: AtomicBool,
    prices: AtomicBool,
    priced: Mutex<Vec<Price>>,
    forget: AtomicU16,
}

thread_local! {
    static ARMED: Arc<Armed> = Arc::default();
}

pub(crate) fn armed() -> Arc<Armed> {
    ARMED.with(Arc::clone)
}

pub(crate) fn verifies_stored(run: &Run<'_>) -> bool {
    run.armed.verify_stored.load(Ordering::Relaxed)
}

pub(crate) fn forget_bits(run: &Run<'_>) -> u16 {
    run.armed.forget.load(Ordering::Relaxed)
}

pub(crate) fn prices_armed(run: &Run<'_>) -> bool {
    run.armed.prices.load(Ordering::Relaxed)
}

pub(crate) fn record_prices(run: &Run<'_>, prices: Vec<Price>) {
    if run.armed.prices.load(Ordering::Relaxed) {
        lock(&run.armed.priced).extend(prices);
    }
}

/// Leaves the read kinds `kinds` out of every record the next builds on
/// this thread store (#3303).
pub fn forget_reads(kinds: &[ReadKind]) {
    let bits = kinds.iter().fold(0, |bits, &k| bits | 1u16 << (k as u8));
    ARMED.with(|a| a.forget.store(bits, Ordering::Relaxed));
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

/// The bodies that the checked entry of module `m` in `out` has for a checked
/// build, if the run held its entry.
#[must_use]
pub fn checked_bodies(out: &crate::Output, m: usize) -> Option<Vec<Vec<u8>>> {
    let section = out.checks[m].as_ref()?.get(3)?;
    let index = crate::body_index(section, hd_base::BuildProfile::Checked)?;
    let bodies = index.into_iter();
    Some(bodies.map(|(_, at)| section.bytes[at].to_vec()).collect())
}

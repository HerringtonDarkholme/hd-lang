//! What `tests/unit` reaches inside the driver: the feature `testing`,
//! which only the crate's own dev-dependency turns on, so a normal build
//! neither compiles nor exports it. The unit tests live outside `src` so
//! that a test build compiles this library once, not again in test mode
//! (`[lib] test = false`).
//!
//! It holds wrappers of crate-root items the tests call, re-exports from
//! the private modules whose algorithms they test whole, and the switches
//! of the checks `own::test_hooks` runs inside a build.
//!
//! Cost: nothing in a normal build; with the feature, one thread-local
//! read per build and one flag read per hook it passes
//! (`own::test_hooks`).

pub use crate::front::op as front_op;
pub use crate::front::{
    probe_corrupt_leaves, probe_front_request, probe_session_ended_by, with_front_spawn_limit,
};
pub use crate::host::blobs::with_blob_bytes as with_host_blob_bytes;
pub use crate::host::op as host_op;
pub use crate::host::{TestHost, with_host_call_counts};
pub use crate::opt_answers::{back_op, probe_back_request};
pub use crate::own::test_hooks::{ReadKind, forget_reads, verify_stored_bodies};
pub use crate::selfhost::crew_answers;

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

pub use crate::own::test_hooks::{Price, arm_prices, take_prices};

//! What `tests/unit` reaches inside the driver: the feature `testing`,
//! which only the crate's own dev-dependency turns on, so a normal build
//! neither compiles nor exports it. The unit tests live outside `src` so
//! that a test build compiles this library once, not again in test mode
//! (`[lib] test = false`).

use std::cell::Cell;

pub use crate::host::blobs::with_blob_bytes as with_host_blob_bytes;
pub use crate::host::op as host_op;
pub use crate::host::pool::with_front_spawn_limit;
pub use crate::host::{TestHost, with_host_call_counts};
use crate::selfhost::Until;

thread_local! {
    static EDITED: Cell<u8> = const { Cell::new(0) };
}

/// Keys the next builds on this thread as another build of a stage would: 1 for
/// the driver or the front stage, 2 for the optimizer and 3 for the emitter; 0 as
/// this one.
pub fn edit_stage(stage: u8) {
    EDITED.set(stage);
}

pub(crate) fn edited_stage() -> Option<Until> {
    match EDITED.get() {
        1 => Some(Until::Front),
        2 => Some(Until::Opt),
        3 => Some(Until::Code),
        _ => None,
    }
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

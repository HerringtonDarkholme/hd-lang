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

pub use crate::own::test_hooks::{ReadKind, forget_reads, verify_stored_bodies};
pub use crate::selfhost::crew_answers;
pub use crate::skims::FileSkim;

/// The modules of `packages` as a run finds them when it opens.
///
/// # Errors
/// The stage failed.
pub fn modules(packages: &[hd_project::PackageIn<'_>]) -> Result<hd_project::ModuleTable, String> {
    let sets: Vec<_> = packages.iter().map(|p| p.sources).collect();
    let opening = crate::modules::Opening {
        packages,
        sets: &sets,
        settings: &crate::modules::Settings {
            single_file: false,
            checked: false,
            report: false,
            profile: None,
            hosts: &[],
            repl: None,
        },
        records: crate::modules::Records {
            store: &hd_cache::MemoryStore::default(),
            toolchain: hd_base::Hash128(0),
        },
        executor: crate::Executor::Serial(crate::sched::SerialOrder::Priority),
    };
    Ok(opening.open()?.0.table)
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

/// The checked entry of module `m` in `out`, if it was checked.
#[must_use]
pub fn checked_entry(out: &crate::Output, m: usize) -> Option<&std::sync::Arc<[u8]>> {
    out.checks[m].as_ref()
}

/// The bodies of a checked program entry, for a checked build: each body's key
/// and byte range.
#[must_use]
pub fn body_index(entry: &[u8]) -> Option<Vec<(hd_base::Hash128, std::ops::Range<usize>)>> {
    crate::body_index(entry, hd_base::BuildProfile::Checked)
}

pub use crate::own::test_hooks::{Price, arm_prices, take_prices};

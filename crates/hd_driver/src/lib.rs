#![forbid(unsafe_code)]
//! `hd_driver`: what a run of the compiler takes from its machine. The driver
//! itself is hd (`selfhost/src/driver`), as are the stages it asks. Here are
//! the sources that it reads, the cache, the threads, the clock, the bytes that
//! stages hand on to each other ([`host`]), and what starts a stage
//! ([`selfhost`]). [`command`] runs a request that hd made.

use std::sync::{Arc, Mutex};

pub use hd_base::WasmTarget;
use hd_base::{Hash128, StableHasher};
use hd_cache::CacheStore;
use hd_project::SourceSet;

pub mod command;
pub mod host;
mod report;
pub mod sched;
pub mod selfhost;
mod stdlib;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;
mod toolchains;
mod values;
pub use report::Counters;
pub use stdlib::StandardLibrary;
pub use toolchains::{Toolchains, compiler, toolchains_for};
pub use values::CachePlace;

include!(concat!(env!("OUT_DIR"), "/std_manifest.rs"));

/// The virtual file of `std.rt.entry` ([`RT_SOURCE`]): a unit of its own under `rt/`,
/// so the runtime unit `rt/` uses none of the std modules it uses.
pub const ENTRY_PATH: &str = "rt/entry/mod.hd";

/// `std.rt.entry`: the hd the compiler roots after an entry point or a test case
/// returns (module.entry.exit-report, module.testing.passes): the status
/// `report()` gives, after an `.Err`'s report on standard error
/// (module.entry.err-sources-to-stderr). The driver picks one by the result type:
/// `entry_status` for any `Termination`, `entry_status_error` for a
/// `Result` whose error type implements `Error` and `entry_status_dyn_ref`
/// for the erased `dyn Error`; the last two print the cause chain
/// (module.entry.err-render-chain) on standard error and give status 1
/// (module.entry.termination.err-one). A test case's `Result` goes through
/// the same functions (module.testing.fail-cases). `host_provider` boxes a host
/// provider, the reference an entry installs for a key
/// whose trait has a `&self` or `&mut self` method
/// (req.ref.host.reference-values); the driver roots one instance per such
/// key of an entry row. It is compiler-supplied, like `std.core`.
pub const RT_SOURCE: &str = include_str!("rt_entry.hd");

/// The hash of a source set's paths and stamps, which are its texts' hashes
/// (the std part of the toolchain key, `crates/hd_cache/DESIGN.md` §5.3).
/// `leaf` is a file that no other one's key holds.
/// cost: one listing. It reads no text.
pub fn sources_hash(sources: &dyn SourceSet, leaf: Option<&str>) -> Hash128 {
    let mut h = StableHasher::new("std-sources");
    for e in sources.list() {
        if leaf != Some(e.path.as_str()) {
            h.str(&e.path);
            h.hash(e.stamp);
        }
    }
    h.finish()
}

/// What a program's toolchain key of this compiler with its own std holds, for
/// the compilers that a cache keeps (`selfhost/src/cache/retire.hd`).
#[must_use]
pub fn build_identity() -> Hash128 {
    hd_base::hash128(format!("{} std={:032x}", compiler(), NATIVE_STD_HASH.0).as_bytes())
}

const LAYOUT: u16 = hd_cache::LAYOUT_VERSION;

/// The caller's clock, for stage times only (never in an output).
pub trait Clock: Sync {
    fn now_ns(&self) -> u64;
}

/// A clock that reads zero: the browser and deterministic tests.
pub struct NoClock;

impl Clock for NoClock {
    fn now_ns(&self) -> u64 {
        0
    }
}

/// What the caller supplies for a run.
#[derive(Clone, Copy)]
pub struct Host<'a> {
    /// The installed std source tree or browser bundle.
    pub std: &'a StandardLibrary,
    pub store: &'a dyn CacheStore,
    pub clock: &'a dyn Clock,
    /// How many threads the run may keep busy; one without the feature
    /// `threads`.
    pub threads: usize,
}

impl<'a> Host<'a> {
    /// A run on this thread that reads no clock: what tests and the page
    /// start from.
    #[must_use]
    pub fn serial(std: &'a StandardLibrary, store: &'a dyn CacheStore) -> Self {
        Host {
            std,
            store,
            clock: &NoClock,
            threads: 1,
        }
    }

    fn threads(&self) -> usize {
        if cfg!(feature = "threads") {
            self.threads.max(1)
        } else {
            1
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An index of a program's part as the `u32` that the wire forms hold.
fn u32_of(i: usize) -> u32 {
    // ruled out: each part is a list that a stage wrote, whose count is a `u32`.
    u32::try_from(i).expect("a program's part has fewer than 2^32 of anything")
}

/// A validated cache payload that retains the store's backing allocation.
#[derive(Clone)]
pub struct CacheSection {
    bytes: Arc<[u8]>,
    range: std::ops::Range<usize>,
}

impl CacheSection {
    fn whole(bytes: Arc<[u8]>) -> CacheSection {
        let range = 0..bytes.len();
        CacheSection { bytes, range }
    }

    pub(crate) fn into_arc(self) -> Arc<[u8]> {
        if self.range == (0..self.bytes.len()) {
            self.bytes
        } else {
            Arc::from(&*self)
        }
    }

    /// The `part` of `bytes` that a reader of these gave.
    fn part(bytes: &Arc<[u8]>, part: &[u8]) -> Option<CacheSection> {
        let start = part.as_ptr().addr().checked_sub(bytes.as_ptr().addr())?;
        let range = start..start.checked_add(part.len())?;
        bytes.get(range.clone())?;
        Some(CacheSection {
            bytes: Arc::clone(bytes),
            range,
        })
    }
}

impl std::ops::Deref for CacheSection {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }
}

impl PartialEq for CacheSection {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for CacheSection {}

impl std::fmt::Debug for CacheSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
    }
}

impl AsRef<[u8]> for CacheSection {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

/// Validate the framing once, then retain ranges instead of copying payloads.
fn cache_sections(
    bytes: &Arc<[u8]>,
    key: Hash128,
    toolchain: Hash128,
) -> Option<Vec<CacheSection>> {
    let (header, sections) = hd_cache::decode_entry(bytes).ok()?;
    if header.key != key || header.toolchain != toolchain || header.layout != LAYOUT {
        return None;
    }
    sections
        .into_iter()
        .map(|(_, payload)| CacheSection::part(bytes, payload))
        .collect()
}

/// A failed check of the compiler's own work, in the stage that it names.
#[derive(Clone, Debug)]
pub struct Bug {
    pub stage: &'static str,
    pub what: String,
}

impl Bug {
    fn new(stage: &'static str, what: impl Into<String>) -> Bug {
        let what = what.into();
        Bug { stage, what }
    }
}

/// The stage whose work the jobs of `kind` are, as a report of a bug names it.
fn stage_of(kind: &str) -> &'static str {
    match kind {
        "Parse" => "Parse",
        "UnitIface" => "UnitIface",
        "HeaderCheck" => "HeaderCheck",
        "ModulePrep" | "Body" => "Body",
        "Together" | "PackageResult" => "PackageResult",
        "Collect" => "Collect",
        "Emit" => "Emit",
        "Link" => "Link",
        _ => "UnitGraph",
    }
}

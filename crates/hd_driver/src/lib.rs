#![forbid(unsafe_code)]
//! `hd_driver`: what a run of the compiler takes from its machine. The driver
//! itself is hd (`selfhost/src/driver`), as are the stages it asks. Here are
//! the sources that it reads, the cache, the threads, the clock, the bytes that
//! stages hand on to each other ([`host`]), and what starts a stage
//! ([`selfhost`]). [`command`] runs a request that hd made.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

pub use hd_base::WasmTarget;
use hd_base::{Hash128, StableHasher};
use hd_cache::{CacheStore, SectionEntry};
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

/// A validated cache payload that retains the store's backing allocation. Of
/// one that the entry has packed, each block is unpacked when a reader first
/// looks at it, and copies of the section share that: an edit reads the entries
/// of the whole program, and looks at little of them. Its length it tells
/// without that.
#[derive(Clone)]
pub struct CacheSection {
    bytes: SectionBytes,
    range: std::ops::Range<usize>,
}

#[derive(Clone)]
enum SectionBytes {
    Plain(Arc<[u8]>),
    Packed(Arc<PackedSection>),
}

struct PackedSection {
    entry: Arc<[u8]>,
    payload: std::ops::Range<usize>,
    len: usize,
    /// None for a section of one block, which is then the whole.
    blocks: Box<[std::sync::OnceLock<Vec<u8>>]>,
    whole: std::sync::OnceLock<Vec<u8>>,
}

/// So many plain bytes are worth the threads that wait: 0.1 ms of work.
const PARALLEL: usize = 128 << 10;

/// Unpacks the blocks that `parts` of sections are in, on several threads if
/// they are many. cost: these blocks, each once, and a look at each that one of
/// `parts` is in.
fn open_blocks<'a>(parts: impl Iterator<Item = (&'a CacheSection, std::ops::Range<usize>)>) {
    let mut closed: Vec<(&PackedSection, usize)> = Vec::new();
    let mut len = 0;
    for (section, range) in parts {
        let SectionBytes::Packed(packed) = &section.bytes else {
            continue;
        };
        if range.is_empty() || range.end > section.len() || packed.whole.get().is_some() {
            continue;
        }
        let (first, last) = (
            section.range.start + range.start,
            section.range.start + range.end - 1,
        );
        for n in SectionEntry::block_of(first)..=SectionEntry::block_of(last) {
            let open = (packed.blocks.get(n)).is_some_and(|block| block.get().is_some())
                || packed.plain_block(n).is_some();
            // The next part of a section is often in the same block.
            let same = |&(there, m): &(&PackedSection, usize)| {
                m == n && std::ptr::eq(there, Arc::as_ptr(packed))
            };
            if !open && !closed.last().is_some_and(same) {
                closed.push((packed, n));
                len += packed.block_len(n);
            }
        }
    }
    if len >= PARALLEL {
        sched::par_map(&closed, |(packed, n)| {
            packed.block(*n);
        });
    }
}

impl PackedSection {
    fn unpack(&self, n: usize, to: &mut [u8]) {
        let payload = &self.entry[self.payload.clone()];
        // ruled out: the store gave an entry whose sum is right.
        SectionEntry::unpack_block(payload, n, to).expect("a cache section that unpacks");
    }

    /// cost: its bytes, once.
    fn whole(&self) -> &[u8] {
        self.whole.get_or_init(|| {
            let mut plain = vec![0; self.len];
            if self.blocks.is_empty() {
                self.unpack(0, &mut plain);
                return plain;
            }
            let mut rest = &mut plain[..];
            let mut blocks = Vec::with_capacity(self.blocks.len());
            for at in SectionEntry::blocks(self.len) {
                let (block, after) = rest.split_at_mut(at.len());
                blocks.push(Mutex::new(block));
                rest = after;
            }
            let numbers: Vec<usize> = (0..blocks.len()).collect();
            let unpack = |&n: &usize| self.unpack(n, &mut lock(&blocks[n]));
            if self.len < PARALLEL {
                numbers.iter().for_each(unpack);
            } else {
                sched::par_map(&numbers, unpack);
            }
            drop(blocks);
            plain
        })
    }

    fn block_len(&self, n: usize) -> usize {
        SectionEntry::block_at(self.len, n).len()
    }

    /// Block `n`, if the entry has its plain bytes.
    fn plain_block(&self, n: usize) -> Option<&[u8]> {
        let block = SectionEntry::block(&self.entry[self.payload.clone()], n)?;
        (block.len() == self.block_len(n)).then_some(block)
    }

    /// The plain bytes of block `n`. cost: these, once.
    fn block(&self, n: usize) -> &[u8] {
        let Some(block) = self.blocks.get(n) else {
            return self.whole();
        };
        if let Some(plain) = self.plain_block(n) {
            return plain;
        }
        block.get_or_init(|| {
            let mut plain = vec![0; self.block_len(n)];
            self.unpack(n, &mut plain);
            plain
        })
    }

    /// The bytes `range`, which are in it. cost: the blocks that they are in,
    /// each once, and a copy if these are several.
    fn read(&self, range: std::ops::Range<usize>) -> Cow<'_, [u8]> {
        if self.blocks.is_empty() || self.whole.get().is_some() {
            return Cow::Borrowed(&self.whole()[range]);
        }
        let mut out = Cow::Borrowed(&[][..]);
        if range.is_empty() {
            return out;
        }
        let first = SectionEntry::block_of(range.start);
        for n in first..=SectionEntry::block_of(range.end - 1) {
            let at = SectionEntry::block_at(self.len, n);
            let block = self.block(n);
            let (from, to) = (range.start.max(at.start), range.end.min(at.end));
            let part = &block[from - at.start..to - at.start];
            if out.is_empty() {
                out = Cow::Borrowed(part);
            } else {
                out.to_mut().extend_from_slice(part);
            }
        }
        out
    }
}

impl CacheSection {
    fn whole(bytes: Arc<[u8]>) -> CacheSection {
        let (range, bytes) = (0..bytes.len(), SectionBytes::Plain(bytes));
        CacheSection { bytes, range }
    }

    /// The plain bytes of the section that it is of. cost: these, once, if that
    /// is packed.
    fn backing(&self) -> &[u8] {
        match &self.bytes {
            SectionBytes::Plain(bytes) => bytes,
            SectionBytes::Packed(packed) => packed.whole(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.range.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    /// The bytes `range` of these, or none when they end before it does. A
    /// reader of a part asks here and not for the whole.
    pub(crate) fn read(&self, range: std::ops::Range<usize>) -> Option<Cow<'_, [u8]>> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }
        let range = self.range.start + range.start..self.range.start + range.end;
        Some(match &self.bytes {
            SectionBytes::Plain(bytes) => Cow::Borrowed(&bytes[range]),
            SectionBytes::Packed(packed) => packed.read(range),
        })
    }

    pub(crate) fn into_arc(self) -> Arc<[u8]> {
        match self.bytes {
            SectionBytes::Plain(bytes) if self.range == (0..bytes.len()) => bytes,
            _ => Arc::from(&*self),
        }
    }

    /// The bytes `range` of these, in the same allocation.
    fn slice(&self, range: std::ops::Range<usize>) -> CacheSection {
        let start = self.range.start;
        CacheSection {
            bytes: self.bytes.clone(),
            range: start + range.start..start + range.end,
        }
    }

    /// The section whose `payload` a reader of `entry` gave.
    fn part(entry: &Arc<[u8]>, section: SectionEntry, payload: &[u8]) -> Option<CacheSection> {
        let start = payload.as_ptr().addr().checked_sub(entry.as_ptr().addr())?;
        let range = start..start.checked_add(payload.len())?;
        entry.get(range.clone())?;
        let entry = Arc::clone(entry);
        if !section.is_packed() {
            let bytes = SectionBytes::Plain(entry);
            return Some(CacheSection { bytes, range });
        }
        let len = section.plain_len(payload)?;
        let blocks = SectionEntry::blocks(len).len();
        let blocks = if blocks > 1 { blocks } else { 0 };
        let packed = PackedSection {
            entry,
            payload: range,
            len,
            blocks: (0..blocks).map(|_| std::sync::OnceLock::new()).collect(),
            whole: std::sync::OnceLock::new(),
        };
        Some(CacheSection {
            bytes: SectionBytes::Packed(Arc::new(packed)),
            range: 0..len,
        })
    }
}

impl std::ops::Deref for CacheSection {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.backing()[self.range.clone()]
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
        .map(|(section, payload)| CacheSection::part(bytes, section, payload))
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

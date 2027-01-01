//! The `CacheStore` interface, entry kinds, entry framing, the memory
//! store and the eviction plan (`crates/hd_cache/DESIGN.md` §5.2,
//! §5.4, §5.7, §5.8; `docs/compiler/data-structures.md` §3.20). The disk store is an
//! hd program, `selfhost/src/cache/`.

use hd_base::{Hash128, HashMap};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, Mutex};

/// Entry kinds (§5.2). A kind's discriminant is written into its entries,
/// so removing or reordering one bumps `LAYOUT_VERSION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum EntryKind {
    Iface,
    Check,
    Graph,
    Depfiles,
    Clpack,
    Link,
    Parse,
    Lint,
    Owned,
    /// One instance's emitted unit, before the link's finish (#2423).
    Unit,
    /// A module's uses index, beside its `check` entry under the same key:
    /// what each name it spells refers to, which references read.
    Uses,
    /// The deep hash of each declaration of a program, under the items of its
    /// modules.
    Decls,
    /// What a call of an instance does in a release build, by what its callees
    /// do (#3384).
    Effects,
    /// What the link of one program made of an instance's unit, for the next
    /// link of that program (`selfhost/src/wasm_opt/kept.hd`).
    Linked,
    /// The row of a deep type, by its hash, which the bodies of `Owned` entries
    /// name (`pkg.types.wire.Deep`).
    Deep,
    /// What the last collection of a program asked and made, for the next one
    /// of that program (`hd_driver`'s `recollect.rs`).
    Collected,
}

impl EntryKind {
    pub const ALL: [EntryKind; 16] = [
        EntryKind::Iface,
        EntryKind::Check,
        EntryKind::Graph,
        EntryKind::Depfiles,
        EntryKind::Clpack,
        EntryKind::Link,
        EntryKind::Parse,
        EntryKind::Lint,
        EntryKind::Owned,
        EntryKind::Unit,
        EntryKind::Uses,
        EntryKind::Decls,
        EntryKind::Effects,
        EntryKind::Linked,
        EntryKind::Deep,
        EntryKind::Collected,
    ];
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            EntryKind::Iface => "iface",
            EntryKind::Check => "check",
            EntryKind::Graph => "graph",
            EntryKind::Depfiles => "depfiles",
            EntryKind::Clpack => "clpack",
            EntryKind::Link => "link",
            EntryKind::Parse => "parse",
            EntryKind::Lint => "lint",
            EntryKind::Owned => "owned",
            EntryKind::Unit => "unit",
            EntryKind::Uses => "uses",
            EntryKind::Decls => "decls",
            EntryKind::Effects => "effects",
            EntryKind::Linked => "linked",
            EntryKind::Deep => "deep",
            EntryKind::Collected => "collected",
        }
    }
}

/// The store interface (§5.8). The core never awaits storage.
///
/// What a store gives is what was put, so its readers check no sum: one that
/// reads entries which another process may have written, or a disk may have
/// harmed, gives those that [`is_whole`] alone.
pub trait CacheStore: Sync {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>>;
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]);
    fn touch(&self, kind: EntryKind, key: &Hash128);
    /// Reads an entry the caller computes at once on a miss, whatever its
    /// kind, so a store that claims misses claims this one too (#1932).
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.get(kind, key)
    }
    /// A missed computation produced no cacheable entry. Release its
    /// claim before another query can wait; completed entries awaiting
    /// publication keep their claims until publication. Stores without
    /// claims have nothing to release.
    fn abandon(&self, _kind: EntryKind, _key: &Hash128) {}
    /// Whether this store holds the claim on an entry it missed: other
    /// runs wait for it, so the caller computes and puts it now.
    fn claims(&self, _kind: EntryKind, _key: &Hash128) -> bool {
        false
    }
    /// A run starts that reads and writes entries of `toolchains`. A store
    /// that lets go of what a replaced compiler made keeps those of a compiler
    /// that still runs, whichever build wrote them.
    fn runs(&self, _toolchains: &[Hash128]) {}
}

type Entries = Mutex<HashMap<(EntryKind, Hash128), Arc<[u8]>>>;

/// The memory store: the browser's store and tests (§5.8). New entries
/// are kept so the JS host can drain and write them back.
#[derive(Default)]
pub struct MemoryStore {
    entries: Entries,
    new: Mutex<Vec<(EntryKind, Hash128)>>,
}

impl MemoryStore {
    /// The entries written since the last drain, in write order.
    pub fn drain_new(&self) -> Vec<(EntryKind, Hash128)> {
        std::mem::take(&mut *self.new.lock().expect("new"))
    }
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.lock().expect("entries").len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The bytes its entries hold, which a host caps (the store never evicts).
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.entries
            .lock()
            .expect("entries")
            .values()
            .map(|b| b.len())
            .sum()
    }
}

impl CacheStore for MemoryStore {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.entries
            .lock()
            .expect("entries")
            .get(&(kind, *key))
            .cloned()
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.entries
            .lock()
            .expect("entries")
            .insert((kind, *key), Arc::from(bytes));
        self.new.lock().expect("new").push((kind, *key));
    }
    fn touch(&self, _: EntryKind, _: &Hash128) {}
}

/// A long-lived process's memory of the entries its recent runs read or
/// wrote (`hd lsp`, issue #3265): each run reads through it
/// ([`Recent::over`]), so a request after an edit decodes from memory what
/// the last request read from disk. Entries are content-addressed, so a
/// remembered entry is never stale. Cost: it holds the entries of the last
/// two runs and no others: [`Recent::turn`], after each run, forgets what
/// the run before it touched and this one did not.
#[derive(Default)]
pub struct Recent {
    /// The entries this run touched, and those only the run before did.
    runs: Mutex<(EntryMap, EntryMap)>,
}

type EntryMap = HashMap<(EntryKind, Hash128), Arc<[u8]>>;

impl Recent {
    /// A run's store: this memory over `inner`.
    #[must_use]
    pub fn over<'a>(&'a self, inner: &'a dyn CacheStore) -> RecentRun<'a> {
        RecentRun {
            recent: self,
            inner,
        }
    }

    /// Ends a run: what it did not touch of the run before is forgotten.
    pub fn turn(&self) {
        let mut runs = self.lock();
        runs.1 = std::mem::take(&mut runs.0);
    }

    /// The number of entries held.
    #[must_use]
    pub fn len(&self) -> usize {
        let runs = self.lock();
        runs.0.len() + runs.1.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, (EntryMap, EntryMap)> {
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        let mut runs = self.lock();
        if let Some(bytes) = runs.0.get(&(kind, *key)) {
            return Some(Arc::clone(bytes));
        }
        let bytes = runs.1.remove(&(kind, *key))?;
        runs.0.insert((kind, *key), Arc::clone(&bytes));
        Some(bytes)
    }

    fn keep(&self, kind: EntryKind, key: &Hash128, bytes: Arc<[u8]>) {
        self.lock().0.insert((kind, *key), bytes);
    }
}

/// One run's store over a [`Recent`] memory: reads look in the memory,
/// then in the inner store, and remember what they find; writes go to
/// both. Claims, touches and publication are the inner store's.
pub struct RecentRun<'a> {
    recent: &'a Recent,
    inner: &'a dyn CacheStore,
}

impl CacheStore for RecentRun<'_> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.recent.get(kind, key) {
            return Some(bytes);
        }
        let bytes = self.inner.get(kind, key)?;
        self.recent.keep(kind, key, Arc::clone(&bytes));
        Some(bytes)
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.recent.get(kind, key) {
            return Some(bytes);
        }
        let bytes = self.inner.get_claimed(kind, key)?;
        self.recent.keep(kind, key, Arc::clone(&bytes));
        Some(bytes)
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.recent.keep(kind, key, Arc::from(bytes));
        self.inner.put(kind, key, bytes);
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        self.inner.touch(kind, key);
    }
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        self.inner.abandon(kind, key);
    }
    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.inner.claims(kind, key)
    }
    fn runs(&self, toolchains: &[Hash128]) {
        self.inner.runs(toolchains);
    }
}

/// The 64-byte entry header (`docs/compiler/data-structures.md` §3.20), little-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryHeader {
    pub kind: EntryKind,
    pub layout: u16,
    pub key: Hash128,
    pub toolchain: Hash128,
    pub payload_len: u64,
    pub checksum: u64,
    pub nsections: u32,
    pub flags: u32,
}

pub const MAGIC: &[u8; 4] = b"HDCE";
pub const HEADER_LEN: usize = 64;
pub const SECTION_LEN: usize = 16;

/// A section table row: kind, flags, rows and the payload offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionEntry {
    pub kind: u16,
    pub flags: u16,
    pub rows: u32,
    pub offset: u64,
}

/// The flag of a section that is packed: its payload is its plain length, where
/// each of its blocks ends after that, if it has more than one, and the blocks.
/// A block ([`SectionEntry::blocks`]) is compressed by LZ4; one as long as its
/// plain bytes is these. Lengths and ends are `u32`.
const PACKED: u16 = 1;

/// How many plain bytes a block has. A reader of a part of a section unpacks
/// the blocks that the part is in, and most ask the start, where a section has
/// its table, so the first ones are shorter.
const BLOCK: usize = 32 << 10;
const FIRST: usize = 4 << 10;
/// The first block of `BLOCK` bytes. Those before it are `FIRST` bytes long
/// together with what is before them, twice, and so on.
const FULL: usize = (BLOCK / FIRST).ilog2() as usize + 1;

/// A section shorter than this stays plain.
#[cfg(feature = "disk")]
const SHORT: usize = 128;

/// LZ4 gives at most so many bytes for one.
const MOST: usize = 255;

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes) as usize)
}

impl SectionEntry {
    /// Whether the payload is not the plain bytes.
    #[must_use]
    pub const fn is_packed(&self) -> bool {
        self.flags & PACKED != 0
    }

    /// How long the plain section of `payload` is, without a look at the rest;
    /// none when that many bytes cannot come of it.
    #[must_use]
    pub fn plain_len(&self, payload: &[u8]) -> Option<usize> {
        if !self.is_packed() {
            return Some(payload.len());
        }
        let len = number(payload, 0)?;
        (len / MOST < payload.len()).then_some(len)
    }

    /// The plain bytes that each block of a packed section `len` long has.
    pub fn blocks(len: usize) -> impl ExactSizeIterator<Item = Range<usize>> {
        let count = if len == 0 {
            0
        } else {
            Self::block_of(len - 1) + 1
        };
        (0..count).map(move |n| Self::block_at(len, n))
    }

    /// The plain bytes that block `n` of a packed section `len` long has, if it
    /// has so many blocks. cost: O(1).
    #[must_use]
    pub fn block_at(len: usize, n: usize) -> Range<usize> {
        let start = |n: usize| match n {
            0 => 0,
            1..FULL => FIRST << (n - 1),
            _ => (n - FULL + 1) * BLOCK,
        };
        start(n)..len.min(start(n + 1))
    }

    /// The block that byte `at` of a packed section is in.
    #[must_use]
    pub const fn block_of(at: usize) -> usize {
        if at < BLOCK {
            (at / FIRST + 1).next_power_of_two().ilog2() as usize
        } else {
            FULL - 1 + at / BLOCK
        }
    }

    /// Block `n` of the packed section `payload`: its plain bytes if it is as
    /// long as they are. None for one that is damaged.
    #[must_use]
    pub fn block(payload: &[u8], n: usize) -> Option<&[u8]> {
        let count = Self::blocks(number(payload, 0)?).len();
        if count < 2 {
            payload.get(4..)
        } else {
            let start = if n == 0 { 0 } else { number(payload, n * 4)? };
            let end = number(payload, 4 + n * 4)?;
            payload.get(4 + count * 4..)?.get(start..end)
        }
    }

    /// Writes the plain bytes of block `n` of the packed section `payload`,
    /// whose length is that of `to`. None for one that is damaged.
    pub fn unpack_block(payload: &[u8], n: usize, to: &mut [u8]) -> Option<()> {
        let packed = Self::block(payload, n)?;
        if packed.len() == to.len() {
            to.copy_from_slice(packed);
            return Some(());
        }
        (unpack(packed, to) == Some(to.len())).then_some(())
    }

    /// The plain bytes of the section; none for one that is damaged. cost: its
    /// bytes, if it is packed.
    #[must_use]
    pub fn plain<'a>(&self, payload: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        if !self.is_packed() {
            return Some(payload.into());
        }
        let mut plain = vec![0; self.plain_len(payload)?];
        for (n, at) in Self::blocks(plain.len()).enumerate() {
            Self::unpack_block(payload, n, &mut plain[at])?;
        }
        Some(plain.into())
    }
}

#[cfg(feature = "disk")]
fn unpack(packed: &[u8], plain: &mut [u8]) -> Option<usize> {
    lz4_flex::block::decompress_into(packed, plain).ok()
}

/// A store that only memory has takes no packed section.
#[cfg(not(feature = "disk"))]
fn unpack(_: &[u8], _: &mut [u8]) -> Option<usize> {
    None
}

/// Puts the payload of section `n` at the end of `out`, and gives its flags.
#[cfg(feature = "disk")]
fn put_payload(out: &mut Vec<u8>, bytes: &[u8], kind: EntryKind, n: usize) -> u16 {
    use lz4_flex::block::{compress_into, get_maximum_output_size};
    let at = out.len();
    if packs(kind, n) && bytes.len() >= SHORT {
        let number = |n: usize| u32::try_from(n).expect("section").to_le_bytes();
        out.extend_from_slice(&number(bytes.len()));
        let blocks = SectionEntry::blocks(bytes.len());
        let count = blocks.len();
        let ends = if count < 2 { 0 } else { count * 4 };
        let first = at + 4 + ends;
        out.resize(first, 0);
        for (n, block) in blocks.map(|at| &bytes[at]).enumerate() {
            let start = out.len();
            out.resize(start + get_maximum_output_size(block.len()), 0);
            let len = compress_into(block, &mut out[start..]).expect("it has room");
            out.truncate(start + len);
            // One that hardly gets shorter is not worth what a reader pays.
            if len * 3 >= block.len() * 2 {
                out.truncate(start);
                out.extend_from_slice(block);
            }
            if ends > 0 {
                let end = number(out.len() - first);
                out[at + 4 + n * 4..][..4].copy_from_slice(&end);
            }
        }
        if out.len() - at < bytes.len() {
            return PACKED;
        }
        out.truncate(at);
    }
    out.extend_from_slice(bytes);
    0
}

#[cfg(not(feature = "disk"))]
fn put_payload(out: &mut Vec<u8>, bytes: &[u8], _: EntryKind, _: usize) -> u16 {
    out.extend_from_slice(bytes);
    0
}

/// Whether section `n` of an entry of `kind` may be packed: the functions of a
/// module as the check leaves them, which are the most of the cache and of
/// which an edit reads few. What it reads of the whole program stays plain, as
/// the items of each module (section 2 of `check`) and what the back end was
/// told of each function (`owned`): packed too, those take an edit 5 ms more
/// of 100. The units of a link are short and many, so that packing them takes
/// a clean build 1% longer for 2% of the cache.
#[cfg(feature = "disk")]
const fn packs(kind: EntryKind, n: usize) -> bool {
    matches!(kind, EntryKind::Check) && n != 2
}

pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    let h = hd_base::hash128(bytes).0;
    u64::try_from(h & u128::from(u64::MAX)).expect("low half")
}

/// The most bytes of one entry, which bounds what a corrupt index can make
/// a reader allocate. The disk store leaves a larger entry out.
pub const MAX_ENTRY: usize = 64 * 1024 * 1024;

/// Frames sections into one entry: header, section table, payloads. The
/// functions of a module are packed by LZ4, block by block, where that makes
/// them a third shorter and the entries may go to a disk. A reader
/// unpacks only the blocks that it looks at ([`SectionEntry::block`]).
/// `RocksDB` and Turbopack keep their blocks so. zstd would make them a
/// third shorter still, and takes three times as long to write and eight to
/// read.
///
/// cost: a pass over the bytes, and one over what it makes of them.
#[must_use]
pub fn encode_entry(
    kind: EntryKind,
    layout: u16,
    key: Hash128,
    toolchain: Hash128,
    flags: u32,
    sections: &[(u16, u32, &[u8])],
) -> Vec<u8> {
    // The table and the payloads are written in place, sized up front, and the
    // table and the header's length and checksum are filled in after them
    // (#2630).
    let table_len = sections.len() * SECTION_LEN;
    let payload_len: usize = sections.iter().map(|s| 4 + s.2.len()).sum();
    let mut out = Vec::with_capacity(HEADER_LEN + table_len + payload_len);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(kind as u16).to_le_bytes());
    out.extend_from_slice(&layout.to_le_bytes());
    out.extend_from_slice(&key.0.to_le_bytes());
    out.extend_from_slice(&toolchain.0.to_le_bytes());
    let sums = out.len();
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(
        &u32::try_from(sections.len())
            .expect("sections")
            .to_le_bytes(),
    );
    out.extend_from_slice(&flags.to_le_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);
    out.resize(HEADER_LEN + table_len, 0);
    for (i, &(skind, rows, bytes)) in sections.iter().enumerate() {
        let offset = out.len();
        out.extend_from_slice(&[0; 4]);
        let flags = put_payload(&mut out, bytes, kind, i);
        let len = u32::try_from(out.len() - offset - 4).expect("section");
        out[offset..offset + 4].copy_from_slice(&len.to_le_bytes());
        let row = &mut out[HEADER_LEN + i * SECTION_LEN..][..SECTION_LEN];
        row[..2].copy_from_slice(&skind.to_le_bytes());
        row[2..4].copy_from_slice(&flags.to_le_bytes());
        row[4..8].copy_from_slice(&rows.to_le_bytes());
        row[8..].copy_from_slice(&(offset as u64).to_le_bytes());
    }
    let body = &out[HEADER_LEN..];
    let (len, sum) = (body.len() as u64, checksum(body));
    out[sums..sums + 8].copy_from_slice(&len.to_le_bytes());
    out[sums + 8..sums + 16].copy_from_slice(&sum.to_le_bytes());
    out
}

/// Why an entry was rejected; a rejected entry is a miss (§5.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryError {
    Short,
    Magic,
    Kind,
    Section,
}

fn le<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N], EntryError> {
    b.get(at..at + N)
        .and_then(|s| s.try_into().ok())
        .ok_or(EntryError::Short)
}

/// Checks and splits an entry into its header and section payloads.
pub type Sections<'a> = Vec<(SectionEntry, &'a [u8])>;

/// Whether `bytes` are one entry as it was made: its length and its sum. What
/// reads an entry from outside its process asks this once, when it reads it.
/// cost: one hash of the bytes.
#[must_use]
pub fn is_whole(bytes: &[u8]) -> bool {
    decode_header(bytes).is_ok_and(|header| {
        let body = &bytes[HEADER_LEN..];
        body.len() as u64 == header.payload_len && checksum(body) == header.checksum
    })
}

/// Reads only the fixed-size header for storage decisions. Consumers
/// of the payload still check its sections through `decode_entry`.
fn decode_header(bytes: &[u8]) -> Result<EntryHeader, EntryError> {
    if bytes.len() < HEADER_LEN {
        return Err(EntryError::Short);
    }
    if &bytes[..4] != MAGIC {
        return Err(EntryError::Magic);
    }
    let kind_n = u16::from_le_bytes(le(bytes, 4)?);
    let kind = *EntryKind::ALL
        .get(kind_n as usize)
        .ok_or(EntryError::Kind)?;
    Ok(EntryHeader {
        kind,
        layout: u16::from_le_bytes(le(bytes, 6)?),
        key: Hash128(u128::from_le_bytes(le(bytes, 8)?)),
        toolchain: Hash128(u128::from_le_bytes(le(bytes, 24)?)),
        payload_len: u64::from_le_bytes(le(bytes, 40)?),
        checksum: u64::from_le_bytes(le(bytes, 48)?),
        nsections: u32::from_le_bytes(le(bytes, 56)?),
        flags: u32::from_le_bytes(le(bytes, 60)?),
    })
}

/// The toolchain that made `bytes`, if they are an entry.
#[must_use]
pub fn entry_toolchain(bytes: &[u8]) -> Option<Hash128> {
    decode_header(bytes).ok().map(|header| header.toolchain)
}

/// Splits an entry, which its store gave whole ([`CacheStore`]). The payload of
/// a section may be packed ([`SectionEntry::plain`]).
/// cost: one step for each section; it reads no payload.
pub fn decode_entry(bytes: &[u8]) -> Result<(EntryHeader, Sections<'_>), EntryError> {
    let h = decode_header(bytes)?;
    if (bytes.len() - HEADER_LEN) as u64 != h.payload_len {
        return Err(EntryError::Short);
    }
    let mut out = Vec::new();
    for i in 0..h.nsections as usize {
        let at = HEADER_LEN + i * SECTION_LEN;
        let s = SectionEntry {
            kind: u16::from_le_bytes(le(bytes, at)?),
            flags: u16::from_le_bytes(le(bytes, at + 2)?),
            rows: u32::from_le_bytes(le(bytes, at + 4)?),
            offset: u64::from_le_bytes(le(bytes, at + 8)?),
        };
        let off = usize::try_from(s.offset).map_err(|_| EntryError::Section)?;
        let len = u32::from_le_bytes(le(bytes, off)?) as usize;
        let payload = bytes
            .get(off + 4..off + 4 + len)
            .ok_or(EntryError::Section)?;
        out.push((s, payload));
    }
    Ok((h, out))
}

#[cfg(test)]
mod tests {
    use super::{
        CacheStore, EntryKind, MemoryStore, Recent, SectionEntry, decode_entry, encode_entry,
        is_whole,
    };
    use hd_base::Hash128;

    #[test]
    fn entry_round_trip_and_corruption_is_a_miss() {
        let e = encode_entry(
            EntryKind::Check,
            1,
            Hash128(9),
            Hash128(3),
            0,
            &[(1, 2, b"ab"), (2, 0, b"")],
        );
        let (h, secs) = decode_entry(&e).expect("decodes");
        assert_eq!(h.kind, EntryKind::Check);
        assert_eq!(h.key, Hash128(9));
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0].1, b"ab");
        assert!(is_whole(&e));
        for at in [40, 48, super::HEADER_LEN, e.len() - 1] {
            let mut bad = e.clone();
            bad[at] ^= 1;
            assert!(!is_whole(&bad), "{at}");
        }
        assert!(!is_whole(&e[..e.len() - 1]) && !is_whole(&e[..9]) && !is_whole(b""));
        assert!(decode_entry(&e[..e.len() - 1]).is_err());
    }

    /// A section reads back whether it was packed or not, whole and by the
    /// block, and a length that its bytes cannot fill is refused before any room
    /// is made.
    #[cfg(feature = "disk")]
    #[test]
    fn a_section_is_packed_where_that_is_shorter() {
        let noise: Vec<u8> = (0..6_000u64)
            .flat_map(|n| hd_base::hash128(&n.to_le_bytes()).0.to_le_bytes())
            .collect();
        let long = [&noise[..50_000], &vec![5; 50_000]].concat();
        let bodies = [&[][..], &[5; 100], &noise, &[5; 10_000], &long];
        let sections = bodies.map(|body| (1, 2, body));
        let (key, tc) = (Hash128(9), Hash128(3));
        let entry = encode_entry(EntryKind::Check, 1, key, tc, 7, &sections);
        assert!(is_whole(&entry) && entry.len() < noise.len() + 51_000);
        let (_, read) = decode_entry(&entry).expect("decodes");
        for ((row, payload), body) in read.iter().zip(bodies) {
            assert_eq!(row.plain_len(payload), Some(body.len()));
            assert_eq!(row.plain(payload).as_deref(), Some(body));
        }
        let packed = |read: &[(SectionEntry, &[u8])]| -> Vec<bool> {
            read.iter().map(|section| section.0.is_packed()).collect()
        };
        assert_eq!(packed(&read), [false, false, false, true, true]);
        for (n, at) in SectionEntry::blocks(long.len()).enumerate() {
            let mut block = vec![0; at.len()];
            SectionEntry::unpack_block(read[4].1, n, &mut block).expect("a block");
            assert_eq!(block, long[at]);
        }
        for (row, payload) in [read[3], read[4]] {
            for len in [9_000u32, 20_000, 99_999, u32::MAX] {
                let mut bad = payload.to_vec();
                bad[..4].copy_from_slice(&len.to_le_bytes());
                assert!(row.plain(&bad).is_none(), "{len}");
            }
            assert!(row.plain(&payload[..3]).is_none());
            assert!(row.plain(&payload[..payload.len() - 1]).is_none());
        }
        // What every edit reads of the whole program stays plain.
        let module = encode_entry(EntryKind::Check, 1, key, tc, 7, &[sections[3]; 4]);
        let (_, read) = decode_entry(&module).expect("decodes");
        assert_eq!(packed(&read), [true, true, false, true]);
    }

    #[test]
    fn memory_store_drains_new_entries() {
        let s = MemoryStore::default();
        s.put(EntryKind::Iface, &Hash128(1), b"x");
        assert_eq!(
            s.get(EntryKind::Iface, &Hash128(1)).as_deref(),
            Some(&b"x"[..])
        );
        assert_eq!(s.drain_new().len(), 1);
        assert!(s.drain_new().is_empty());
        s.put(EntryKind::Iface, &Hash128(2), b"yz");
        assert_eq!(s.bytes(), 3);
    }

    #[test]
    fn recent_keeps_the_last_two_runs_entries() {
        let disk = MemoryStore::default();
        let key = |n: u8| Hash128(u128::from(n));
        disk.put(EntryKind::Parse, &key(1), b"one");
        disk.put(EntryKind::Parse, &key(2), b"two");
        let recent = Recent::default();
        // Run 1 reads both and writes a third.
        let run = recent.over(&disk);
        assert_eq!(&*run.get(EntryKind::Parse, &key(1)).unwrap(), b"one");
        assert_eq!(&*run.get(EntryKind::Parse, &key(2)).unwrap(), b"two");
        run.put(EntryKind::Check, &key(3), b"three");
        assert_eq!(&*disk.get(EntryKind::Check, &key(3)).unwrap(), b"three");
        recent.turn();
        assert_eq!(recent.len(), 3);
        // Run 2 reads one from memory, though the disk lost it.
        let empty = MemoryStore::default();
        let run = recent.over(&empty);
        assert_eq!(&*run.get(EntryKind::Parse, &key(1)).unwrap(), b"one");
        recent.turn();
        // Run 3 touches nothing: run 1's other entries are gone.
        assert_eq!(recent.len(), 1);
        recent.turn();
        assert!(recent.is_empty());
    }
}

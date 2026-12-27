//! The `CacheStore` interface, entry kinds, entry framing, the memory
//! store and the eviction plan (`crates/hd_cache/DESIGN.md` §5.2,
//! §5.4, §5.7, §5.8; `docs/compiler/data-structures.md` §3.20). The disk store is in
//! `disk.rs`.

use hd_base::{Hash128, HashMap};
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
}

impl EntryKind {
    pub const ALL: [EntryKind; 14] = [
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
        }
    }
}

/// The store interface (§5.8). The core never awaits storage.
pub trait CacheStore: Sync {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>>;
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]);
    fn touch(&self, kind: EntryKind, key: &Hash128);
    /// Publishes one run's pending entries. A store may share publication
    /// work; other implementations preserve the individual put order.
    /// Gives whether it took them all, so that a read finds each from here
    /// on. One that does not, as on a full disk, leaves them to the caller.
    fn put_many(&self, entries: &[(EntryKind, Hash128, Arc<[u8]>)]) -> bool {
        for (kind, key, bytes) in entries {
            self.put(*kind, key, bytes);
        }
        true
    }
    /// Called as an entry is put: whether a store that defers its writes
    /// publishes now, as other runs wait (#1932).
    fn wanted(&self, _kind: EntryKind, _key: &Hash128) -> bool {
        false
    }
    /// After a miss: whether a store that defers its writes publishes now
    /// and reads again, because this store is about to wait for another
    /// run and must not keep entries that run may wait for.
    fn flush_requested(&self) -> bool {
        false
    }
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

/// A session's store (docs/compiler/live-execution.md): reads look in its own memory
/// first and fall through to the inner store; writes stay in memory, so
/// per-input entries never reach the inner (disk) store.
pub struct OverlayStore<'a> {
    inner: &'a dyn CacheStore,
    memory: MemoryStore,
}

impl<'a> OverlayStore<'a> {
    #[must_use]
    pub fn new(inner: &'a dyn CacheStore) -> Self {
        Self {
            inner,
            memory: MemoryStore::default(),
        }
    }
    /// The session-only entries written so far.
    #[must_use]
    pub fn memory(&self) -> &MemoryStore {
        &self.memory
    }
}

impl CacheStore for OverlayStore<'_> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.memory
            .get(kind, key)
            .or_else(|| self.inner.get(kind, key))
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.memory.put(kind, key, bytes);
    }
    /// Only an entry the inner store holds needs a touch; a memory entry
    /// has no age to refresh.
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        if self.memory.get(kind, key).is_none() {
            self.inner.touch(kind, key);
        }
    }
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        self.inner.abandon(kind, key);
    }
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
    fn wanted(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.inner.wanted(kind, key)
    }
    fn flush_requested(&self) -> bool {
        self.inner.flush_requested()
    }
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        self.inner.abandon(kind, key);
    }
    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.inner.claims(kind, key)
    }
}

/// How many bytes of entries wait in memory before a [`DeferredStore`]
/// publishes them. Only a cold run of a large program makes more, whose
/// peak they are part of: a check of the compiler's own sources puts
/// 106 MB. `RocksDB`'s write buffer has a bound for the same reason.
const WAITING_BYTES: usize = 16 << 20;

/// A key stays readable after publication. Its queued bit belongs to
/// this batch only, so another put after a flush schedules it again.
struct DeferredEntry {
    bytes: Arc<[u8]>,
    queued: bool,
}

#[derive(Default)]
struct Waiting {
    entries: HashMap<(EntryKind, Hash128), DeferredEntry>,
    order: Vec<(EntryKind, Hash128)>,
    /// The bytes put since the last batch was taken.
    bytes: usize,
}

/// A command's store that prints, then publishes (§5.4): writes wait in
/// memory until [`DeferredStore::publish`] or the drop, so a command
/// prints its diagnostics before any entry reaches the inner store.
/// Reads see the waiting entries, so a run's hits never depend on when it
/// publishes. A run killed before it publishes loses only those entries.
/// One that puts more than [`WAITING_BYTES`] publishes each time that many
/// wait, and holds those that the inner store took no longer.
pub struct DeferredStore<S: CacheStore> {
    inner: S,
    waiting: Mutex<Waiting>,
}

impl<S: CacheStore> DeferredStore<S> {
    #[must_use]
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            waiting: Mutex::default(),
        }
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn cached(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.waiting()
            .entries
            .get(&(kind, *key))
            .map(|entry| Arc::clone(&entry.bytes))
    }

    /// Publish the latest bytes once per key, in first-write order.
    /// Snapshot the batch under the same lock as put, then release it
    /// before entering the inner store, which may wait for another run.
    pub fn publish(&self) {
        self.publish_batch();
    }

    /// As [`Self::publish`], and gives what the inner store took.
    fn publish_batch(&self) -> Vec<(EntryKind, Hash128, Arc<[u8]>)> {
        let entries = {
            let mut waiting = self.waiting();
            waiting.bytes = 0;
            // cost: one lookup per distinct pending key. No scan of
            // previous batches when a contested miss forces a flush.
            std::mem::take(&mut waiting.order)
                .into_iter()
                .map(|(kind, key)| {
                    // ruled out: put queues only installed entries and never removes them.
                    let entry = waiting.entries.get_mut(&(kind, key)).expect("queued entry");
                    entry.queued = false;
                    (kind, key, Arc::clone(&entry.bytes))
                })
                .collect::<Vec<_>>()
        };
        if self.inner.put_many(&entries) {
            entries
        } else {
            Vec::new()
        }
    }

    /// Publishes what waits, and forgets it once the inner store has it, so
    /// a read finds each entry in one or the other. An entry put again
    /// meanwhile stays. cost: two lookups per entry of the batch.
    fn spill(&self) {
        let entries = self.publish_batch();
        let mut waiting = self.waiting();
        for (kind, key, bytes) in entries {
            let id = (kind, key);
            let taken = |held: &DeferredEntry| !held.queued && Arc::ptr_eq(&held.bytes, &bytes);
            if waiting.entries.get(&id).is_some_and(taken) {
                waiting.entries.remove(&id);
            }
        }
    }

    /// The second read of a miss, after this store published: the first
    /// read may have claimed the key, and the caller computes and puts
    /// only on a miss. On a hit another run published the entry in
    /// between, so no put follows and the claim ends here (#2037): a
    /// claim nobody completes would stay held by a finished task, which a
    /// later wait on this thread would hold across that wait. Cost: one
    /// claim lookup per contested miss that hits on the second read.
    fn read_again(
        &self,
        found: Option<Arc<[u8]>>,
        kind: EntryKind,
        key: &Hash128,
    ) -> Option<Arc<[u8]>> {
        if found.is_some() {
            self.inner.abandon(kind, key);
        }
        found
    }
}

impl<S: CacheStore> Drop for DeferredStore<S> {
    /// Publishes what is left, before the inner store drops.
    fn drop(&mut self) {
        let _span = hd_base::trace::span("phase", || "publish".to_owned());
        self.publish();
    }
}

impl<S: CacheStore> CacheStore for DeferredStore<S> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.cached(kind, key) {
            return Some(bytes);
        }
        let found = self.inner.get(kind, key);
        if found.is_none() && self.inner.flush_requested() {
            self.publish();
            return self.read_again(self.inner.get(kind, key), kind, key);
        }
        found
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.cached(kind, key) {
            return Some(bytes);
        }
        let found = self.inner.get_claimed(kind, key);
        if found.is_none() && self.inner.flush_requested() {
            self.publish();
            return self.read_again(self.inner.get_claimed(kind, key), kind, key);
        }
        found
    }
    /// A put entry is completed and awaits publication, so it keeps its
    /// claim until [`Self::publish`] (the trait's rule); only an unput
    /// miss's claim ends here.
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        if !self.waiting().entries.contains_key(&(kind, *key)) {
            self.inner.abandon(kind, key);
        }
    }
    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.inner.claims(kind, key)
    }
    /// Waits in memory, unless other runs wait: then it is published now,
    /// with every entry put before it, in order, so they need not wait for
    /// this command and find what it keys (an interface's read list goes
    /// after the interface).
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        // Like RocksDB's indexed write batch, replace an existing
        // value without adding a second position in the batch.
        let entry = DeferredEntry {
            bytes: Arc::from(bytes),
            queued: true,
        };
        let id = (kind, *key);
        let full = {
            let mut waiting = self.waiting();
            waiting.bytes += bytes.len();
            if !waiting
                .entries
                .insert(id, entry)
                .is_some_and(|old| old.queued)
            {
                waiting.order.push(id);
            }
            waiting.bytes >= WAITING_BYTES
        };
        if full {
            self.spill();
        } else if self.inner.wanted(kind, key) {
            self.publish();
        }
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        if !self.waiting().entries.contains_key(&(kind, *key)) {
            self.inner.touch(kind, key);
        }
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

fn checksum(bytes: &[u8]) -> u64 {
    let h = hd_base::hash128(bytes).0;
    u64::try_from(h & u128::from(u64::MAX)).expect("low half")
}

/// The most bytes of one entry, which bounds what a corrupt index can make
/// a reader allocate. The disk store leaves a larger entry out.
pub const MAX_ENTRY: usize = 64 * 1024 * 1024;

/// Frames sections into one entry: header, section table, payloads.
#[must_use]
pub fn encode_entry(
    kind: EntryKind,
    layout: u16,
    key: Hash128,
    toolchain: Hash128,
    flags: u32,
    sections: &[(u16, u32, &[u8])],
) -> Vec<u8> {
    // Cost: each section's bytes are copied once, into the entry (#2630):
    // the table and payload are written in place, sized up front, and the
    // header's length and checksum are filled in after the body.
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
    let mut offset = HEADER_LEN + table_len;
    for &(skind, rows, bytes) in sections {
        out.extend_from_slice(&skind.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&rows.to_le_bytes());
        out.extend_from_slice(&(offset as u64).to_le_bytes());
        offset += 4 + bytes.len();
    }
    for &(_, _, bytes) in sections {
        out.extend_from_slice(&u32::try_from(bytes.len()).expect("section").to_le_bytes());
        out.extend_from_slice(bytes);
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
    Checksum,
    Section,
}

fn le<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N], EntryError> {
    b.get(at..at + N)
        .and_then(|s| s.try_into().ok())
        .ok_or(EntryError::Short)
}

/// Checks and splits an entry into its header and section payloads.
pub type Sections<'a> = Vec<(SectionEntry, &'a [u8])>;

/// Reads only the fixed-size header for storage decisions. Consumers
/// of the payload still validate the entire entry through `decode_entry`.
pub(crate) fn decode_header(bytes: &[u8]) -> Result<EntryHeader, EntryError> {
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

/// Checks and splits an entry.
pub fn decode_entry(bytes: &[u8]) -> Result<(EntryHeader, Sections<'_>), EntryError> {
    let h = decode_header(bytes)?;
    let body = &bytes[HEADER_LEN..];
    if body.len() as u64 != h.payload_len || checksum(body) != h.checksum {
        return Err(EntryError::Checksum);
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

/// The eviction shard of a key: its first byte (§5.7, 256 shards).
#[must_use]
pub fn shard_of(key: Hash128) -> u8 {
    u8::try_from(key.0 >> 120).expect("top byte")
}

#[cfg(test)]
mod tests {
    use super::{
        CacheStore, DeferredStore, EntryKind, MemoryStore, OverlayStore, Recent, decode_entry,
        encode_entry,
    };
    use hd_base::Hash128;
    use std::sync::Arc;

    /// A borrowed memory store, so a test still reads it after the
    /// deferred store that owns this view drops.
    struct Shared<'a>(&'a MemoryStore);

    impl CacheStore for Shared<'_> {
        fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
            self.0.get(kind, key)
        }
        fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
            self.0.put(kind, key, bytes);
        }
        fn touch(&self, kind: EntryKind, key: &Hash128) {
            self.0.touch(kind, key);
        }
    }

    #[test]
    fn deferred_store_publishes_only_the_last_bytes_in_first_write_order() {
        let inner = MemoryStore::default();
        let store = DeferredStore::new(Shared(&inner));
        let key = Hash128(1);
        store.put(EntryKind::Graph, &key, b"first");
        store.put(EntryKind::Check, &key, b"other kind");
        store.put(EntryKind::Graph, &key, b"second");
        store.put(EntryKind::Graph, &key, b"last");
        store.publish();
        assert_eq!(
            inner.drain_new(),
            [(EntryKind::Graph, key), (EntryKind::Check, key)]
        );
        assert_eq!(
            inner.get(EntryKind::Graph, &key).as_deref(),
            Some(&b"last"[..])
        );
        store.put(EntryKind::Graph, &key, b"next");
        store.publish();
        assert_eq!(inner.drain_new(), [(EntryKind::Graph, key)]);
        assert_eq!(
            inner.get(EntryKind::Graph, &key).as_deref(),
            Some(&b"next"[..])
        );
    }

    #[test]
    fn deferred_store_reads_waiting_entries_and_publishes_them_in_order() {
        let inner = MemoryStore::default();
        inner.put(EntryKind::Iface, &Hash128(1), b"disk");
        inner.drain_new();
        let d = DeferredStore::new(Shared(&inner));
        d.put(EntryKind::Check, &Hash128(2), b"two");
        d.put(EntryKind::Parse, &Hash128(3), b"three");
        assert!(
            inner.drain_new().is_empty(),
            "nothing published before publish"
        );
        assert_eq!(
            d.get(EntryKind::Check, &Hash128(2)).as_deref(),
            Some(&b"two"[..])
        );
        assert_eq!(
            d.get(EntryKind::Iface, &Hash128(1)).as_deref(),
            Some(&b"disk"[..])
        );
        d.publish();
        assert_eq!(
            inner.drain_new(),
            [
                (EntryKind::Check, Hash128(2)),
                (EntryKind::Parse, Hash128(3))
            ]
        );
        d.put(EntryKind::Link, &Hash128(4), b"four");
        drop(d);
        assert_eq!(inner.drain_new(), [(EntryKind::Link, Hash128(4))]);
        assert_eq!(
            inner.get(EntryKind::Link, &Hash128(4)).as_deref(),
            Some(&b"four"[..])
        );
    }

    #[test]
    fn deferred_store_holds_no_more_than_its_bound() {
        let inner = MemoryStore::default();
        let d = DeferredStore::new(Shared(&inner));
        let entry = |k: u8| vec![k; super::WAITING_BYTES / 4];
        for k in 0..3 {
            d.put(EntryKind::Check, &Hash128(k.into()), &entry(k));
        }
        assert!(inner.is_empty(), "three quarters wait");
        for k in 3..9 {
            d.put(EntryKind::Check, &Hash128(k.into()), &entry(k));
        }
        assert_eq!(inner.len(), 8);
        assert_eq!(d.waiting().entries.len(), 1);
        for k in 0..9 {
            let found = d.get(EntryKind::Check, &Hash128(k.into()));
            assert_eq!(found.as_deref(), Some(&entry(k)[..]));
        }
        drop(d);
        assert_eq!(inner.len(), 9);
    }

    /// A store on a full disk.
    struct Full;
    impl CacheStore for Full {
        fn get(&self, _: EntryKind, _: &Hash128) -> Option<Arc<[u8]>> {
            None
        }
        fn put(&self, _: EntryKind, _: &Hash128, _: &[u8]) {}
        fn put_many(&self, _: &[(EntryKind, Hash128, Arc<[u8]>)]) -> bool {
            false
        }
        fn touch(&self, _: EntryKind, _: &Hash128) {}
    }

    #[test]
    fn deferred_store_keeps_what_the_inner_store_does_not_take() {
        let d = DeferredStore::new(Full);
        for k in 0..3 {
            d.put(
                EntryKind::Check,
                &Hash128(k),
                &vec![1; super::WAITING_BYTES],
            );
        }
        for k in 0..3 {
            assert!(d.get(EntryKind::Check, &Hash128(k)).is_some());
        }
    }

    /// A store that records the claims its callers abandon.
    #[derive(Default)]
    struct Abandons(std::sync::Mutex<Vec<(EntryKind, Hash128)>>);

    impl CacheStore for &Abandons {
        fn get(&self, _: EntryKind, _: &Hash128) -> Option<Arc<[u8]>> {
            None
        }
        fn put(&self, _: EntryKind, _: &Hash128, _: &[u8]) {}
        fn touch(&self, _: EntryKind, _: &Hash128) {}
        fn abandon(&self, kind: EntryKind, key: &Hash128) {
            self.0.lock().unwrap().push((kind, *key));
        }
    }

    /// An entry put and waiting for publication is completed, so it
    /// keeps its claim; an unput miss's abandon reaches the inner store.
    #[test]
    fn deferred_store_abandons_only_unput_entries() {
        let inner = Abandons::default();
        let d = DeferredStore::new(&inner);
        d.put(EntryKind::Check, &Hash128(1), b"one");
        d.abandon(EntryKind::Check, &Hash128(1));
        d.abandon(EntryKind::Check, &Hash128(2));
        d.abandon(EntryKind::Iface, &Hash128(1));
        assert_eq!(
            *inner.0.lock().unwrap(),
            [
                (EntryKind::Check, Hash128(2)),
                (EntryKind::Iface, Hash128(1))
            ]
        );
    }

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
        let mut bad = e.clone();
        *bad.last_mut().expect("byte") ^= 1;
        assert!(decode_entry(&bad).is_err());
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

    #[test]
    fn overlay_reads_through_and_writes_to_memory() {
        let inner = MemoryStore::default();
        inner.put(EntryKind::Iface, &Hash128(1), b"disk");
        let o = OverlayStore::new(&inner);
        assert_eq!(
            o.get(EntryKind::Iface, &Hash128(1)).as_deref(),
            Some(&b"disk"[..])
        );
        o.put(EntryKind::Iface, &Hash128(1), b"mem");
        o.put(EntryKind::Check, &Hash128(2), b"new");
        assert_eq!(
            o.get(EntryKind::Iface, &Hash128(1)).as_deref(),
            Some(&b"mem"[..])
        );
        assert_eq!(inner.len(), 1);
        assert_eq!(
            inner.get(EntryKind::Iface, &Hash128(1)).as_deref(),
            Some(&b"disk"[..])
        );
        assert_eq!(o.memory().len(), 2);
    }
}

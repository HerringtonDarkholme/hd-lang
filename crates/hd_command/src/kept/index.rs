//! Concurrent lock-free / per-shard read-only reader for the `pack-v3`
//! compile-cache index (`selfhost/src/cache/format.hd`, `view.hd`).
//!
//! Writes, compaction, claims, and GC stay solely in the `cache` stage
//! (`selfhost/src/cache/`). This module reads only the immutable and
//! atomically replaced files (`index/<x>.log`, `index/<x>/head`,
//! `index/<x>/<bucket>`, `index/<x>/<id>.seg`, `runs/<record>`) across 16
//! independent shards so worker threads never serialize behind `Store.stage`
//! on either cache hits or unclaimed misses.
//!
//! cost: on a cold cache (missing shard log), one atomic load per lookup
//! (`empty` fast path). On a warm cache, one sharded read-lock lookup in the
//! shard's cached log overlay + one O(log(rows)) binary search of a cached
//! bucket page (and at most O(log2(pending)) cached segment buckets). Seqlock
//! and vanished-pack reloads are bounded to [`MAX_RETRIES`].

use std::cmp::Ordering;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use hd_base::{Hash128, HashMap, HashSet, StableHasher};
use hd_cache::EntryKind;

use super::Entry;
use super::machine;
use super::packs::{PackPool, PackRead, is_gone};

pub(super) const HEADER: usize = 32;
pub(super) const ROW: usize = 58;
const SLOTS: usize = 70;
const HEAD_LEN: usize = 64;
const LOG_HEADER: usize = 112;
const LOG_FRAME: usize = 20;
const OP: usize = 59;
const SEG_ENTRY: usize = 16;
const MAX_LEVEL: u32 = 24;
pub(super) const MAX_INDEX: usize = 67_108_864;
const MAX_ENTRY: u64 = hd_cache::MAX_ENTRY as u64;

const PAGE_MAGIC: u64 = 0x3230_4547_4150_4448; // HDPAGE02
const RECORD_MAGIC: u64 = 0x3143_524e_5552_4448; // HDRUNRC1
const HEAD_MAGIC: u64 = 0x3130_4441_4548_4448; // HDHEAD01
const LOG_MAGIC: u64 = 0x3130_3047_4f4c_4448; // HDLOG001

const SHARDS: usize = 16;

/// Upper bound on concurrent fold/spill/vanished-pack retries in one lookup.
/// Each retry corresponds to another process committing a new fold, spill, or
/// eviction; past this bound the lookup treats the entry as a miss.
const MAX_RETRIES: usize = 16;

/// Where an entry lies in a pack, and when it was last used (Unix seconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Location {
    pub(super) pack: Hash128,
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) used: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Set(Location),
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Head {
    level: u32,
    split: u64,
    epoch: u32,
}

fn low64(hash: Hash128) -> u64 {
    u64::try_from(hash.0 & u128::from(u64::MAX)).expect("low half")
}

impl Head {
    fn bucket(self, hash: Hash128) -> u64 {
        let size = 1u64 << u64::from(self.level);
        let lo = low64(hash);
        let low = lo & (size - 1);
        if low < self.split {
            lo & (2 * size - 1)
        } else {
            low
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Segment {
    id: Hash128,
    level: u32,
    rows: u64,
    len: u64,
}

impl Segment {
    fn bucket(self, hash: Hash128) -> u64 {
        low64(hash) & ((1u64 << u64::from(self.level)) - 1)
    }

    fn entry_at(bucket: u64) -> u64 {
        HEADER as u64 + bucket * SEG_ENTRY as u64
    }

    fn ops_at(self) -> u64 {
        Self::entry_at(1u64 << u64::from(self.level))
    }

    fn range(self, entry: &[u8]) -> Option<(u64, usize)> {
        if entry.len() != SEG_ENTRY {
            return None;
        }
        let start = u32_at(entry, 0);
        let end = u32_at(entry, 4);
        if start > end || u64::from(end) > self.rows || self.rows > MAX_ENTRY {
            return None;
        }
        let from = self.ops_at() + u64::from(start) * OP as u64;
        let size = usize::try_from(end - start).ok()?.checked_mul(OP)?;
        Some((from, size))
    }
}

/// Verified rows of a page or run record, kept as raw sorted bytes.
pub(super) struct Rows {
    bytes: Vec<u8>,
    count: usize,
    epoch: u32,
}

impl Rows {
    pub(super) const fn empty() -> Self {
        Self {
            bytes: Vec::new(),
            count: 0,
            epoch: 0,
        }
    }

    pub(super) const fn len(&self) -> usize {
        self.count
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The 16-byte checksum from the 32-byte header, or `None` when empty.
    pub(super) fn header_checksum(&self) -> Option<[u8; 16]> {
        self.bytes.get(16..32)?.try_into().ok()
    }

    /// Binary search for `entry`, returning its row index `0..self.count`.
    /// cost: O(log(rows)).
    pub(super) fn find_index(&self, entry: Entry) -> Option<usize> {
        let at = search(&self.bytes, HEADER, ROW, self.count, entry)?;
        Some((at - HEADER) / ROW)
    }

    /// Decodes the location at row index `i`.
    pub(super) fn location_at(&self, i: usize) -> Option<Location> {
        location_at(&self.bytes, HEADER + i * ROW)
    }

    /// Binary search for `entry`, returning its location. cost: O(log(rows)).
    fn find(&self, entry: Entry) -> Option<Location> {
        let at = search(&self.bytes, HEADER, ROW, self.count, entry)?;
        location_at(&self.bytes, at)
    }
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    // ruled out: every caller checks bounds before indexing into a record/row.
    bytes[at..at + N].try_into().expect("fixed-width field")
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(number(bytes, at))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(number(bytes, at))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(number(bytes, at))
}

fn hash_at(bytes: &[u8], at: usize) -> Hash128 {
    Hash128(u128::from_le_bytes(number(bytes, at)))
}

fn index_checksum(slice: &[u8]) -> Hash128 {
    let mut h = StableHasher::new("cache-storage-index-v1");
    h.bytes(slice);
    h.finish()
}

fn segment_checksum(id: Hash128, bucket: u64, start: u32, end: u32, ops: &[u8]) -> u64 {
    let mut h = StableHasher::new("cache-storage-segment-v1");
    h.hash(id);
    h.u64(bucket);
    h.u64(u64::from(start));
    h.u64(u64::from(end));
    h.bytes(ops);
    low64(h.finish())
}

fn key_at(bytes: &[u8], at: usize) -> Option<Entry> {
    let kind = *EntryKind::ALL.get(usize::from(u16_at(bytes, at)))?;
    if kind == EntryKind::Clpack {
        return None;
    }
    Some((kind, hash_at(bytes, at + 2)))
}

fn fields_at(bytes: &[u8], at: usize) -> Location {
    Location {
        pack: hash_at(bytes, at + 18),
        offset: u64_at(bytes, at + 34),
        len: u64_at(bytes, at + 42),
        used: u64_at(bytes, at + 50),
    }
}

fn location_at(bytes: &[u8], at: usize) -> Option<Location> {
    let loc = fields_at(bytes, at);
    if loc.len > MAX_ENTRY || loc.offset.checked_add(loc.len).is_none() {
        return None;
    }
    Some(loc)
}

/// Binary search over `count` sorted keys starting at `start` with `stride`.
/// cost: O(log(count)).
fn search(bytes: &[u8], start: usize, stride: usize, count: usize, entry: Entry) -> Option<usize> {
    let target = (entry.0 as u16, entry.1);
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = usize::midpoint(low, high);
        let at = start + middle * stride;
        let there = (u16_at(bytes, at), hash_at(bytes, at + 2));
        match there.cmp(&target) {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Some(at),
        }
    }
    None
}

fn decode_rows(magic: u64, bytes: Vec<u8>, len_of: fn(usize) -> Option<usize>) -> Option<Rows> {
    let size = bytes.len();
    if !(HEADER..=MAX_INDEX).contains(&size) || u64_at(&bytes, 0) != magic {
        return None;
    }
    let count = u32_at(&bytes, 8) as usize;
    if count > size || len_of(count) != Some(size) {
        return None;
    }
    let rows_end = HEADER.checked_add(count.checked_mul(ROW)?)?;
    if index_checksum(&bytes[HEADER..rows_end]) != hash_at(&bytes, 16) {
        return None;
    }
    let epoch = u32_at(&bytes, 12);
    Some(Rows {
        bytes,
        count,
        epoch,
    })
}

fn page_len(count: usize) -> Option<usize> {
    let blocks = count.div_ceil(SLOTS).max(1);
    HEADER.checked_add(blocks.checked_mul(SLOTS)?.checked_mul(ROW)?)
}

fn record_len(count: usize) -> Option<usize> {
    HEADER.checked_add(count.checked_mul(ROW)?)
}

pub(super) fn decode_record(bytes: Vec<u8>) -> Option<Rows> {
    decode_rows(RECORD_MAGIC, bytes, record_len)
}

fn decode_page(bytes: Vec<u8>) -> Option<Rows> {
    decode_rows(PAGE_MAGIC, bytes, page_len)
}

fn decode_head_at(bytes: &[u8], at: usize) -> Option<Head> {
    if bytes.len() < at + HEAD_LEN || u64_at(bytes, at) != HEAD_MAGIC || u32_at(bytes, at + 12) != 0
    {
        return None;
    }
    if index_checksum(&bytes[at..at + 48]) != hash_at(bytes, at + 48) {
        return None;
    }
    let level = u32_at(bytes, at + 8);
    let split = u64_at(bytes, at + 16);
    if level > MAX_LEVEL || split >= (1u64 << u64::from(level)) {
        return None;
    }
    let epoch_raw = hash_at(bytes, at + 32).0;
    let epoch = u32::try_from(epoch_raw).unwrap_or(0);
    Some(Head {
        level,
        split,
        epoch,
    })
}

fn decode_log_header(bytes: &[u8]) -> Option<(u32, Option<Head>)> {
    if bytes.len() < LOG_HEADER
        || u64_at(bytes, 0) != LOG_MAGIC
        || index_checksum(&bytes[..96]) != hash_at(bytes, 96)
    {
        return None;
    }
    let head = if bytes[16..16 + HEAD_LEN].iter().all(|&b| b == 0) {
        None
    } else {
        Some(decode_head_at(bytes, 16)?)
    };
    Some((u32_at(bytes, 8), head))
}

enum LogOp {
    Set(Entry, Location),
    Remove(Entry),
    Ignore,
    Spilled(Segment),
}

fn decode_op(bytes: &[u8], at: usize) -> Option<LogOp> {
    let body = at + 1;
    match bytes[at] {
        0 => Some(LogOp::Set(key_at(bytes, body)?, location_at(bytes, body)?)),
        1 => Some(LogOp::Remove(key_at(bytes, body)?)),
        2 | 3 => Some(LogOp::Ignore),
        4 => {
            let loc = fields_at(bytes, body);
            let level = u32::try_from(loc.offset).ok()?;
            if level > MAX_LEVEL || loc.len == 0 || loc.used > MAX_ENTRY {
                return None;
            }
            Some(LogOp::Spilled(Segment {
                id: loc.pack,
                level,
                rows: loc.len,
                len: loc.used,
            }))
        }
        _ => None,
    }
}

/// Reads a bounded regular file; `Ok(None)` when absent, `Err` when
/// non-regular, oversized, or unreadable.
pub(super) fn read_small(path: &Path, limit: usize) -> std::io::Result<Option<Vec<u8>>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.file_type().is_file() || meta.len() > limit as u64 {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "not a bounded regular file",
        ));
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn read_head(shard_dir: &Path) -> Option<Head> {
    let bytes = read_small(&shard_dir.join("head"), HEAD_LEN).ok()??;
    if bytes.len() == HEAD_LEN {
        decode_head_at(&bytes, 0)
    } else {
        None
    }
}

struct Page {
    rows: Option<Rows>,
    /// Fold epoch that wrote this page (or `u32::MAX` when missing/damaged).
    epoch: AtomicU32,
}

struct SegmentBucket {
    ops: Vec<u8>,
}

impl SegmentBucket {
    fn find(&self, entry: Entry) -> Option<Change> {
        let at = search(&self.ops, 1, OP, self.ops.len() / OP, entry)?;
        match decode_op(&self.ops, at - 1)? {
            LogOp::Set(_, loc) => Some(Change::Set(loc)),
            LogOp::Remove(_) => Some(Change::Removed),
            _ => None,
        }
    }
}

enum BucketError {
    Gone,
    Other,
}

fn read_segment_bucket(
    shard_dir: &Path,
    segment: Segment,
    bucket: u64,
) -> Result<SegmentBucket, BucketError> {
    let path = shard_dir.join(format!("{:032x}.seg", segment.id.0));
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if is_gone(&err) => return Err(BucketError::Gone),
        Err(_) => return Err(BucketError::Other),
    };
    let mut entry = [0u8; SEG_ENTRY];
    match machine::read_at(&file, &mut entry, Segment::entry_at(bucket)) {
        Ok(n) if n == SEG_ENTRY => {}
        Err(err) if is_gone(&err) => return Err(BucketError::Gone),
        _ => return Err(BucketError::Other),
    }
    let Some((from, size)) = segment.range(&entry) else {
        return Err(BucketError::Other);
    };
    let mut ops = vec![0u8; size];
    match machine::read_at(&file, &mut ops, from) {
        Ok(n) if n == size => {}
        Err(err) if is_gone(&err) => return Err(BucketError::Gone),
        _ => return Err(BucketError::Other),
    }
    let sum = segment_checksum(
        segment.id,
        bucket,
        u32_at(&entry, 0),
        u32_at(&entry, 4),
        &ops,
    );
    if sum != u64_at(&entry, 8) {
        return Err(BucketError::Other);
    }
    Ok(SegmentBucket { ops })
}

struct ShardView {
    epoch: u32,
    /// `OnceLock` holds the known head; left uninitialized only when the log
    /// had no fold yet (`head: None`), so a hit in `overlay_rows` probes
    /// `head` once (mirroring `view.hd::View::probed`).
    head: OnceLock<Option<Head>>,
    overlay_rows: HashMap<Entry, Change>,
    segments: Vec<Segment>,
    pages: Arc<RwLock<HashMap<u64, Arc<Page>>>>,
    buckets: RwLock<HashMap<(Hash128, u64), Arc<SegmentBucket>>>,
}

impl ShardView {
    fn read_from_disk(log_path: &Path, shard_dir: &Path) -> Option<Self> {
        let Ok(Some(bytes)) = read_small(log_path, MAX_INDEX) else {
            // Missing log => empty shard (no entries have ever been committed).
            return None;
        };
        let (epoch, head_cell) = match decode_log_header(&bytes) {
            Some((epoch, Some(head))) => (epoch, OnceLock::from(Some(head))),
            Some((epoch, None)) => match read_head(shard_dir) {
                Some(head) => (epoch, OnceLock::from(Some(head))),
                None => (epoch, OnceLock::new()),
            },
            None => {
                let head = read_head(shard_dir);
                let epoch = head.map_or(0, |h| h.epoch);
                let cell = match head {
                    Some(h) => OnceLock::from(Some(h)),
                    None => OnceLock::new(),
                };
                (epoch, cell)
            }
        };
        let mut overlay_rows = HashMap::default();
        let mut segments = Vec::new();
        let mut at = LOG_HEADER.min(bytes.len());
        while at + LOG_FRAME <= bytes.len() {
            let count = u32_at(&bytes, at) as usize;
            let start = at + LOG_FRAME;
            let remaining = bytes.len() - start;
            if count == 0 || count > remaining || count.saturating_mul(OP) > remaining {
                break;
            }
            let end = start + count * OP;
            if index_checksum(&bytes[start..end]) != hash_at(&bytes, at + 4) {
                break;
            }
            let mut decoded = Vec::with_capacity(count);
            let mut valid = true;
            for i in 0..count {
                if let Some(op) = decode_op(&bytes, start + i * OP) {
                    decoded.push(op);
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                break;
            }
            for op in decoded {
                match op {
                    LogOp::Set(key, loc) => {
                        overlay_rows.insert(key, Change::Set(loc));
                    }
                    LogOp::Remove(key) => {
                        overlay_rows.insert(key, Change::Removed);
                    }
                    LogOp::Ignore => {}
                    LogOp::Spilled(seg) => segments.push(seg),
                }
            }
            at = end;
        }
        Some(Self {
            epoch,
            head: head_cell,
            overlay_rows,
            segments,
            pages: Arc::default(),
            buckets: RwLock::default(),
        })
    }

    fn inherit(&mut self, old: &ShardView) {
        if old.epoch == self.epoch {
            self.pages = Arc::clone(&old.pages);
        }
        if !self.segments.is_empty() {
            let old_buckets = old.buckets.read().unwrap_or_else(PoisonError::into_inner);
            let mut new_buckets = HashMap::default();
            for seg in &self.segments {
                for (&(id, bucket), data) in &*old_buckets {
                    if id == seg.id {
                        new_buckets.insert((id, bucket), Arc::clone(data));
                    }
                }
            }
            self.buckets = RwLock::new(new_buckets);
        }
    }

    fn page(&self, shard_dir: &Path, bucket: u64) -> Arc<Page> {
        {
            let pages = self.pages.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(page) = pages.get(&bucket) {
                return Arc::clone(page);
            }
        }
        let path = shard_dir.join(format!("{bucket:016x}"));
        let loaded = match read_small(&path, MAX_INDEX) {
            Ok(Some(bytes)) => match decode_page(bytes) {
                Some(rows) => {
                    let epoch = rows.epoch;
                    Arc::new(Page {
                        rows: Some(rows),
                        epoch: AtomicU32::new(epoch),
                    })
                }
                None => Arc::new(Page {
                    rows: None,
                    epoch: AtomicU32::new(u32::MAX),
                }),
            },
            // Missing or unreadable page under a head that names it: treat as
            // newer than any view so the seqlock check reloads the log.
            _ => Arc::new(Page {
                rows: None,
                epoch: AtomicU32::new(u32::MAX),
            }),
        };
        let mut pages = self.pages.write().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(pages.entry(bucket).or_insert(loaded))
    }

    fn spilled(&self, shard_dir: &Path, entry: Entry) -> Result<Option<Change>, BucketError> {
        for &seg in self.segments.iter().rev() {
            let b = seg.bucket(entry.1);
            let key = (seg.id, b);
            let cached = {
                let buckets = self.buckets.read().unwrap_or_else(PoisonError::into_inner);
                buckets.get(&key).cloned()
            };
            let bucket = if let Some(bucket) = cached {
                bucket
            } else {
                let fresh = Arc::new(read_segment_bucket(shard_dir, seg, b)?);
                let mut buckets = self.buckets.write().unwrap_or_else(PoisonError::into_inner);
                Arc::clone(buckets.entry(key).or_insert(fresh))
            };
            if let Some(change) = bucket.find(entry) {
                return Ok(Some(change));
            }
        }
        Ok(None)
    }
}

struct ShardSlot {
    log_path: PathBuf,
    shard_dir: PathBuf,
    /// Bumped on [`Self::invalidate`] so an in-flight disk read started before
    /// a local publish never caches a stale view or stale `empty` flag.
    generation: AtomicU64,
    /// Fast path for a cold shard (no `<x>.log` on disk yet): one acquire load
    /// returns `None` with zero locking and zero syscalls. Cleared on
    /// [`Index::invalidate`].
    empty: AtomicBool,
    state: RwLock<Option<Arc<ShardView>>>,
    /// Packs vanished from this shard; reloaded at most once per pack.
    lost: RwLock<HashSet<Hash128>>,
}

impl ShardSlot {
    fn new(pack_dir: &Path, shard: usize) -> Self {
        let index_dir = pack_dir.join("index");
        Self {
            log_path: index_dir.join(format!("{shard:x}.log")),
            shard_dir: index_dir.join(format!("{shard:x}")),
            generation: AtomicU64::new(0),
            empty: AtomicBool::new(false),
            state: RwLock::default(),
            lost: RwLock::default(),
        }
    }

    fn current(&self) -> Option<Arc<ShardView>> {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn load(&self) -> Option<Arc<ShardView>> {
        for _ in 0..MAX_RETRIES {
            if self.empty.load(AtomicOrdering::Acquire) {
                return None;
            }
            if let Some(view) = self.current() {
                return Some(view);
            }
            let version = self.generation.load(AtomicOrdering::Acquire);
            let fresh = ShardView::read_from_disk(&self.log_path, &self.shard_dir);
            let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
            if self.generation.load(AtomicOrdering::Acquire) != version {
                continue;
            }
            if let Some(existing) = guard.as_ref() {
                return Some(Arc::clone(existing));
            }
            return if let Some(view) = fresh {
                let view = Arc::new(view);
                *guard = Some(Arc::clone(&view));
                Some(view)
            } else {
                self.empty.store(true, AtomicOrdering::Release);
                None
            };
        }
        None
    }

    /// Replaces `old` with `fresh` (inheriting unchanged pages and segments).
    /// Returns the active view if another thread already replaced `old` or if
    /// `invalidate` ran since `gen`.
    fn replace(
        &self,
        old: &Arc<ShardView>,
        version: u64,
        fresh: Option<ShardView>,
    ) -> Option<Arc<ShardView>> {
        let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if self.generation.load(AtomicOrdering::Acquire) != version {
            return guard.clone();
        }
        if let Some(now) = guard.as_ref()
            && !Arc::ptr_eq(now, old)
        {
            return Some(Arc::clone(now));
        }
        if let Some(mut view) = fresh {
            view.inherit(old);
            let view = Arc::new(view);
            *guard = Some(Arc::clone(&view));
            self.empty.store(false, AtomicOrdering::Release);
            Some(view)
        } else {
            *guard = None;
            self.empty.store(true, AtomicOrdering::Release);
            None
        }
    }

    fn forget(&self) {
        let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
        self.generation.fetch_add(1, AtomicOrdering::AcqRel);
        *guard = None;
        self.empty.store(false, AtomicOrdering::Release);
    }

    fn invalidate(&self) {
        let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
        self.generation.fetch_add(1, AtomicOrdering::AcqRel);
        *guard = None;
        self.lost
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.empty.store(false, AtomicOrdering::Release);
    }
}

/// 16-shard concurrent read-only view of `<root>/pack-v3/index/`.
pub(super) struct Index {
    shards: [ShardSlot; SHARDS],
}

fn shard_of(key: Hash128) -> usize {
    (key.0 >> 124) as usize
}

fn place_of(change: Option<Change>) -> Option<Location> {
    match change {
        Some(Change::Set(loc)) => Some(loc),
        _ => None,
    }
}

impl Index {
    pub(super) fn new(root: &Path) -> Self {
        let pack_dir = root.join("pack-v3");
        Self {
            shards: std::array::from_fn(|shard| ShardSlot::new(&pack_dir, shard)),
        }
    }

    /// Looks up `entry` in the disk index and reads its verified bytes from
    /// `packs`. Returns `(bytes, last_used_unix_secs)`.
    pub(super) fn read(&self, packs: &PackPool, entry: Entry) -> Option<(Arc<[u8]>, u64)> {
        if entry.0 == EntryKind::Clpack {
            return None;
        }
        let slot = &self.shards[shard_of(entry.1)];
        // Fast path for cold caches: one atomic load, zero locks.
        if slot.empty.load(AtomicOrdering::Acquire) {
            return None;
        }
        for _ in 0..MAX_RETRIES {
            let (seen, loc) = Self::locate(slot, entry)?;
            match packs.read(loc.pack, loc.offset, loc.len) {
                PackRead::Hit(bytes) => return Some((bytes, loc.used)),
                PackRead::Miss => return None,
                PackRead::Gone => {
                    let now = slot.current();
                    if now.as_ref().is_none_or(|b| !Arc::ptr_eq(&seen, b)) {
                        continue;
                    }
                    let first = slot
                        .lost
                        .write()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(loc.pack);
                    if !first {
                        return None;
                    }
                    slot.forget();
                }
            }
        }
        None
    }

    /// Clears all cached shard views after this process publishes new entries.
    pub(super) fn invalidate(&self) {
        for slot in &self.shards {
            slot.invalidate();
        }
    }

    fn locate(slot: &ShardSlot, entry: Entry) -> Option<(Arc<ShardView>, Location)> {
        for _ in 0..MAX_RETRIES {
            let view = slot.load()?;
            let mut change = view.overlay_rows.get(&entry).copied();
            if change.is_none() && !view.segments.is_empty() {
                match view.spilled(&slot.shard_dir, entry) {
                    Ok(found) => change = found,
                    Err(BucketError::Gone) => {
                        let version = slot.generation.load(AtomicOrdering::Acquire);
                        let fresh = ShardView::read_from_disk(&slot.log_path, &slot.shard_dir);
                        let same = fresh
                            .as_ref()
                            .is_some_and(|f| f.epoch == view.epoch && f.segments == view.segments);
                        if same {
                            return None;
                        }
                        slot.replace(&view, version, fresh);
                        continue;
                    }
                    Err(BucketError::Other) => return None,
                }
            }
            let head = if change.is_some() {
                *view.head.get_or_init(|| read_head(&slot.shard_dir))
            } else {
                view.head.get().copied().flatten()
            };
            let Some(head) = head else {
                return place_of(change).map(|loc| (view, loc));
            };
            let page = view.page(&slot.shard_dir, head.bucket(entry.1));
            let newer = page.epoch.load(AtomicOrdering::Relaxed) > view.epoch;
            if change.is_some() && !newer {
                return place_of(change).map(|loc| (view, loc));
            }
            let found = page.rows.as_ref().and_then(|rows| rows.find(entry));
            if found.is_some() || !newer {
                return found.map(|loc| (view, loc));
            }
            // Seqlock check: a newer page that lacks the key. Reload the log;
            // if the epoch is unchanged, the fold is still in progress and the
            // log's answer stands.
            let version = slot.generation.load(AtomicOrdering::Acquire);
            let fresh = ShardView::read_from_disk(&slot.log_path, &slot.shard_dir);
            if fresh.as_ref().is_some_and(|f| f.epoch == view.epoch) {
                page.epoch.store(view.epoch, AtomicOrdering::Relaxed);
            }
            slot.replace(&view, version, fresh);
        }
        None
    }
}

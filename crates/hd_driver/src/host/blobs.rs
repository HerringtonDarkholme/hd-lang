//! Zero-copy opaque byte-slice arena (`BlobArena`) for [`super::DriverHost`].
//!
//! `BlobId` is a packed generational `u32` (`0` = canonical empty sentinel;
//! non-zero = `(gen << 22) | index` with `gen` in `1..=1023` and `index` in
//! `0..4_194_304`). Freed slots are recycled on a free-list with incremented
//! generation so long-lived hosts stay O(peak live blobs) while any non-zero
//! `BlobId` that was freed or never allocated is still rejected as an error
//! (never silently treated as empty).
//!
//! Ownership & lifecycle of every blob kind in a run:
//! - Source texts (`Blob::Text`): shares `Texts`'s `Arc<str>` with zero byte
//!   copy; dropped when the owning [`super::RunScope`] ends.
//! - Temporary records & packed rows: freed via `OP_BLOB_FREE` once consumed,
//!   or reclaimed automatically when a scoped sub-run ends via `OP_RUN_END`.
//! - Gathered write payloads (`GATHER_BLOB_IF_CHANGED`): freed atomically by
//!   `OP_CACHE_PUT(PUT_FROM_BLOBS | PUT_FREE_BLOBS)`.
//! - Fire-and-forget cache reads (`CACHE_INLINE`) & writes (without
//!   `PUT_KEEP_BLOBS`) and `KvBoard` claims: never enter `BlobArena`.
//! - Kept sections: shared zero-copy via `Arc<CacheSection>` across stages and
//!   post-run jobs, then dropped when `BlobArena` drops (zero cross-run
//!   retention).
//!
//! Cost: O(1) `push`, `get`, and `free`; allocations in `op_put` happen before
//! acquiring `wlock`; O(output bytes) `gather` (O(0) allocation when
//! `GATHER_BLOB_IF_CHANGED` sees no diff); O(sections) zero-copy `split`.

use std::sync::{Arc, OnceLock, RwLock};

use hd_base::wire::{Reader, Writer};

use super::{RunScope, op, rlock, wlock};
use crate::{CacheSection, u32_of};

const INDEX_BITS: u32 = 22;
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
const MAX_EPOCH: u16 = (1 << (32 - INDEX_BITS)) - 1;

#[inline]
fn pack_id(epoch: u16, idx: u32) -> u32 {
    debug_assert!((1..=MAX_EPOCH).contains(&epoch));
    debug_assert!(idx <= INDEX_MASK);
    (u32::from(epoch) << INDEX_BITS) | idx
}

#[inline]
fn unpack_id(id: u32) -> Option<(u16, usize)> {
    let epoch = (id >> INDEX_BITS) as u16;
    if epoch == 0 {
        return None;
    }
    Some((epoch, (id & INDEX_MASK) as usize))
}

#[inline]
fn next_epoch(epoch: u16) -> u16 {
    if epoch >= MAX_EPOCH { 1 } else { epoch + 1 }
}

#[cfg(feature = "testing")]
mod stats {
    use std::cell::Cell;

    thread_local! {
        static LIVE_BYTES: Cell<usize> = const { Cell::new(0) };
        static PEAK_BYTES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn add(n: usize) {
        if n > 0 {
            LIVE_BYTES.with(|live| {
                let next = live.get() + n;
                live.set(next);
                PEAK_BYTES.with(|peak| {
                    if next > peak.get() {
                        peak.set(next);
                    }
                });
            });
        }
    }

    pub(super) fn sub(n: usize) {
        if n > 0 {
            LIVE_BYTES.with(|live| live.set(live.get().saturating_sub(n)));
        }
    }

    /// Runs `f` while tracking thread-local `BlobArena` live and peak bytes,
    /// returning `(result, end_live_bytes, peak_bytes)`.
    pub fn with_blob_bytes<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
        struct Reset(usize, usize);
        impl Drop for Reset {
            fn drop(&mut self) {
                LIVE_BYTES.with(|l| l.set(self.0));
                PEAK_BYTES.with(|p| p.set(self.1));
            }
        }
        let prev_live = LIVE_BYTES.with(|l| l.replace(0));
        let prev_peak = PEAK_BYTES.with(|p| p.replace(0));
        let _reset = Reset(prev_live, prev_peak);
        let res = f();
        let end_live = LIVE_BYTES.with(Cell::get);
        let peak = PEAK_BYTES.with(Cell::get);
        (res, end_live, peak)
    }
}

#[cfg(feature = "testing")]
pub use stats::with_blob_bytes;

pub(crate) fn empty_section() -> CacheSection {
    static EMPTY: OnceLock<Arc<[u8]>> = OnceLock::new();
    CacheSection::whole(Arc::clone(EMPTY.get_or_init(|| Arc::from(&[][..]))))
}

/// One immutable byte slice held in [`BlobArena`].
#[derive(Clone)]
pub(crate) enum Blob {
    Section(CacheSection),
    Text(Arc<str>),
}

impl Blob {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Section(s) => s,
            Self::Text(t) => t.as_bytes(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    pub(crate) fn into_section(self) -> CacheSection {
        match self {
            Self::Section(s) => s,
            Self::Text(t) => CacheSection::whole(Arc::from(t.as_bytes())),
        }
    }

    #[cfg(feature = "testing")]
    fn owned_bytes(&self) -> usize {
        match self {
            Self::Section(s) => s.len(),
            Self::Text(_) => 0,
        }
    }
}

struct Slot {
    epoch: u16,
    blob: Option<Blob>,
}

#[derive(Default)]
struct ArenaState {
    slots: Vec<Slot>,
    free_list: Vec<u32>,
    live: usize,
}

fn slot_of(state: &ArenaState, id: u32) -> Result<Blob, String> {
    if id == 0 {
        return Ok(Blob::Section(empty_section()));
    }
    let Some((epoch, idx)) = unpack_id(id) else {
        return Err(format!("a freed or unknown blob id {id}"));
    };
    state
        .slots
        .get(idx)
        .filter(|s| s.epoch == epoch)
        .and_then(|s| s.blob.as_ref())
        .cloned()
        .ok_or_else(|| format!("a freed or unknown blob id {id}"))
}

/// Zero-copy opaque blob arena (`BlobId` 0 = empty; non-zero = generational slot).
#[derive(Default)]
pub struct BlobArena {
    state: RwLock<ArenaState>,
}

#[cfg(feature = "testing")]
impl Drop for BlobArena {
    fn drop(&mut self) {
        let total: usize = self
            .state
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .slots
            .drain(..)
            .filter_map(|s| s.blob)
            .map(|b| b.owned_bytes())
            .sum();
        stats::sub(total);
    }
}

impl BlobArena {
    fn push_locked(state: &mut ArenaState, blob: Blob) -> u32 {
        if blob.is_empty() {
            return 0;
        }
        #[cfg(feature = "testing")]
        stats::add(blob.owned_bytes());
        state.live += 1;
        if let Some(idx) = state.free_list.pop() {
            let slot = &mut state.slots[idx as usize];
            slot.blob = Some(blob);
            return pack_id(slot.epoch, idx);
        }
        let idx = u32_of(state.slots.len());
        assert!(
            idx <= INDEX_MASK,
            "BlobArena exceeded {INDEX_MASK} live slots"
        );
        state.slots.push(Slot {
            epoch: 1,
            blob: Some(blob),
        });
        pack_id(1, idx)
    }

    /// Reads the raw bytes of `id`, returning an error if `id` is unknown or freed.
    pub fn read(&self, id: u32) -> Result<Vec<u8>, String> {
        Ok(self.get(id)?.as_bytes().to_vec())
    }

    /// Returns an `Arc<[u8]>` sharing `id`'s backing bytes (zero-copy when whole).
    pub fn read_arc(&self, id: u32) -> Result<Arc<[u8]>, String> {
        if id == 0 {
            return Ok(Arc::from(&[][..]));
        }
        let sec = self.get_section(id)?;
        if sec.range == (0..sec.bytes.len()) {
            Ok(sec.bytes)
        } else {
            Ok(Arc::from(&*sec))
        }
    }

    /// Returns the number of currently live non-empty blobs in this arena.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn live_count(&self) -> usize {
        rlock(&self.state).live
    }

    /// Returns the total allocated slot capacity (live + recycled free-list).
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn slot_count(&self) -> usize {
        rlock(&self.state).slots.len()
    }

    pub(crate) fn push(&self, section: CacheSection) -> u32 {
        if section.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.state);
        Self::push_locked(&mut g, Blob::Section(section))
    }

    pub(crate) fn push_text(&self, text: Arc<str>) -> u32 {
        if text.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.state);
        Self::push_locked(&mut g, Blob::Text(text))
    }

    pub(crate) fn push_owned(&self, bytes: Vec<u8>) -> u32 {
        if bytes.is_empty() {
            return 0;
        }
        // Allocate Arc before taking `wlock`.
        let sec = CacheSection::whole(Arc::from(bytes));
        self.push(sec)
    }

    pub(crate) fn push_many(&self, secs: Vec<Option<CacheSection>>) -> Vec<u32> {
        if secs.is_empty() {
            return Vec::new();
        }
        let mut g = wlock(&self.state);
        secs.into_iter()
            .map(|s| s.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec))))
            .collect()
    }

    pub(crate) fn get(&self, id: u32) -> Result<Blob, String> {
        slot_of(&rlock(&self.state), id)
    }

    /// Resolves `ids` under a single read lock and releases the lock before returning.
    pub(crate) fn get_many(&self, ids: &[u32]) -> Result<Vec<Blob>, String> {
        let g = rlock(&self.state);
        ids.iter().map(|&id| slot_of(&g, id)).collect()
    }

    /// Verifies that every non-zero `id` in `ids` is currently live.
    pub(crate) fn validate_live(&self, ids: &[u32]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let g = rlock(&self.state);
        for &id in ids {
            if id != 0 {
                let _ = slot_of(&g, id)?;
            }
        }
        Ok(())
    }

    pub(crate) fn get_section(&self, id: u32) -> Result<CacheSection, String> {
        Ok(self.get(id)?.into_section())
    }

    /// Drops the backing `Arc` for each non-zero `id` and recycles its slot with
    /// an incremented generation. Rejects unknown or already-freed non-zero ids
    /// so double-free bugs abort cleanly.
    pub(crate) fn free(&self, ids: &[u32]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut dropped = Vec::with_capacity(ids.len());
        let mut g = wlock(&self.state);
        for &id in ids {
            if id == 0 {
                continue;
            }
            let Some((epoch, idx)) = unpack_id(id) else {
                return Err(format!("a freed or unknown blob id {id}"));
            };
            let Some(slot) = g.slots.get_mut(idx).filter(|s| s.epoch == epoch) else {
                return Err(format!("a freed or unknown blob id {id}"));
            };
            let Some(blob) = slot.blob.take() else {
                return Err(format!("a freed or unknown blob id {id}"));
            };
            slot.epoch = next_epoch(slot.epoch);
            g.free_list.push(u32_of(idx));
            g.live -= 1;
            #[cfg(feature = "testing")]
            stats::sub(blob.owned_bytes());
            dropped.push(blob);
        }
        drop(g);
        drop(dropped);
        Ok(())
    }

    /// Frees every `id` in `ids` whose exact `(gen, index)` is still live,
    /// skipping ids already freed earlier (even if their slot was recycled).
    /// Used when a scoped sub-run ends via `OP_RUN_END` or RAII drop.
    pub(crate) fn free_if_live(&self, ids: &[u32]) {
        if ids.is_empty() {
            return;
        }
        let mut dropped = Vec::new();
        let mut g = wlock(&self.state);
        for &id in ids {
            if id == 0 {
                continue;
            }
            let Some((epoch, idx)) = unpack_id(id) else {
                continue;
            };
            let Some(slot) = g.slots.get_mut(idx).filter(|s| s.epoch == epoch) else {
                continue;
            };
            let Some(blob) = slot.blob.take() else {
                continue;
            };
            slot.epoch = next_epoch(slot.epoch);
            g.free_list.push(u32_of(idx));
            g.live -= 1;
            #[cfg(feature = "testing")]
            stats::sub(blob.owned_bytes());
            dropped.push(blob);
        }
        drop(g);
        drop(dropped);
    }

    /// Serves `OP_BLOB_PUT`: allocates all `Arc`s BEFORE locking `self.state`,
    /// then locks once to push them and tracks them in `scope`.
    pub(crate) fn op_put(
        &self,
        scope: &RunScope<'_>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let (pack, count) = (r.u8() != 0, r.count());
        let raw: Vec<&[u8]> = (0..count).map(|_| r.blob()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_PUT request".to_owned());
        }
        // Build all allocations before acquiring the arena write lock.
        let secs: Vec<Option<CacheSection>> = raw
            .iter()
            .map(|&b| (!b.is_empty()).then(|| CacheSection::whole(Arc::from(b))))
            .collect();
        let (packed_sec, packed_len) = if pack {
            let mut pw = Writer {
                bytes: Vec::with_capacity(raw.iter().map(|b| 4 + b.len()).sum()),
            };
            for b in &raw {
                pw.blob(b);
            }
            let len = u32_of(pw.bytes.len());
            let sec = (!pw.bytes.is_empty()).then(|| CacheSection::whole(pw.bytes.into()));
            (sec, len)
        } else {
            (None, 0)
        };

        let mut g = wlock(&self.state);
        let ids: Vec<u32> = secs
            .into_iter()
            .map(|s| s.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec))))
            .collect();
        let packed_id = packed_sec.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec)));
        drop(g);
        scope.track(packed_id);
        scope.track_many(&ids);

        let mut w = Writer::default();
        w.u32(packed_id);
        w.u32(packed_len);
        w.len_of(&ids);
        for id in ids {
            w.u32(id);
        }
        Ok(w.bytes)
    }

    /// Serves `OP_BLOB_READ`: reads a full blob, a byte range, or one
    /// length-prefixed payload starting at `off`.
    pub(crate) fn op_read(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (id, off, len) = (r.u32(), r.u32() as usize, r.u32());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_READ request".to_owned());
        }
        let blob = self.get(id)?;
        let bytes = blob.as_bytes();
        let slice = match len {
            op::READ_ALL => bytes.get(off..),
            op::READ_LEN_PREFIXED => bytes.get(off..off.saturating_add(4)).and_then(|h| {
                let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
                bytes.get(off + 4..off.saturating_add(4).saturating_add(n))
            }),
            n => bytes.get(off..off.saturating_add(n as usize)),
        };
        Ok(slice.unwrap_or_default().to_vec())
    }

    /// Serves `OP_BLOB_GATHER`: concatenates inline bytes, blobs, slices, and
    /// length-prefixed blobs with optional equality checks against an old blob.
    /// In `GATHER_BLOB_IF_CHANGED` mode, allocates nothing if unchanged.
    pub(crate) fn op_gather(
        &self,
        scope: &RunScope<'_>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        enum Src<'a> {
            Inline(&'a [u8]),
            Blob(Blob),
            Slice(Blob, usize, usize),
        }
        impl Src<'_> {
            fn bytes(&self) -> &[u8] {
                match self {
                    Self::Inline(b) => b,
                    Self::Blob(s) => s.as_bytes(),
                    Self::Slice(s, off, len) => s
                        .as_bytes()
                        .get(*off..off.saturating_add(*len))
                        .unwrap_or(&[]),
                }
            }
        }

        let mode = r.u8();
        if !matches!(
            mode,
            op::GATHER_BYTES | op::GATHER_BLOB | op::GATHER_BLOB_IF_CHANGED
        ) {
            return Err(format!("an unknown OP_BLOB_GATHER mode {mode}"));
        }
        let (mut changed, count) = (r.u8() != 0, r.count());
        let mut pieces: Vec<(Src<'_>, bool)> = Vec::with_capacity(count);
        let g = rlock(&self.state);
        for _ in 0..count {
            match r.u8() {
                op::PIECE_INLINE => pieces.push((Src::Inline(r.blob()), false)),
                op::PIECE_LEN_INLINE => pieces.push((Src::Inline(r.blob()), true)),
                op::PIECE_BLOB => pieces.push((Src::Blob(slot_of(&g, r.u32())?), false)),
                op::PIECE_LEN_BLOB => pieces.push((Src::Blob(slot_of(&g, r.u32())?), true)),
                op::PIECE_SLICE => {
                    let (id, off, len) = (r.u32(), r.u32() as usize, r.u32() as usize);
                    pieces.push((Src::Slice(slot_of(&g, id)?, off, len), false));
                }
                op::PIECE_BLOB_EQ => {
                    let (id, old_id, old_off, old_len) =
                        (r.u32(), r.u32(), r.u32() as usize, r.u32() as usize);
                    let built = slot_of(&g, id)?;
                    if !changed {
                        changed = old_id == 0
                            || slot_of(&g, old_id)?
                                .as_bytes()
                                .get(old_off..old_off.saturating_add(old_len))
                                != Some(built.as_bytes());
                    }
                    pieces.push((Src::Blob(built), false));
                }
                other => return Err(format!("an unknown OP_BLOB_GATHER piece tag {other}")),
            }
        }
        drop(g);
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_GATHER request".to_owned());
        }
        if mode == op::GATHER_BLOB_IF_CHANGED && !changed {
            return Ok(vec![0; 9]);
        }
        let total: usize = pieces
            .iter()
            .map(|(s, p)| s.bytes().len() + usize::from(*p) * 4)
            .sum();
        let mut out = Writer {
            bytes: Vec::with_capacity(total),
        };
        for (src, prefixed) in &pieces {
            if *prefixed {
                out.blob(src.bytes());
            } else {
                out.bytes.extend_from_slice(src.bytes());
            }
        }
        if mode == op::GATHER_BYTES {
            return Ok(out.bytes);
        }
        let len = u32_of(out.bytes.len());
        let id = scope.push_blob(CacheSection::whole(out.bytes.into()));
        let mut w = Writer::default();
        w.u32(id);
        w.u32(len);
        w.u8(u8::from(changed));
        Ok(w.bytes)
    }

    /// Serves batched `OP_BLOB_SPLIT`: `[count: u32, (id: u32, off: u32, len: u32, mask: u16)*]`.
    /// Zero-copy splits length-prefixed sections inside each blob slice.
    pub(crate) fn op_split(
        &self,
        scope: &RunScope<'_>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let items: Vec<(u32, usize, usize, u16)> = (0..r.count())
            .map(|_| {
                let (id, off, len) = (r.u32(), r.u32() as usize, r.u32() as usize);
                let mask = u16::from_le_bytes([r.u8(), r.u8()]);
                (id, off, len, mask)
            })
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_SPLIT request".to_owned());
        }
        let mut w = Writer::default();
        for (id, off, len, mask) in items {
            let whole = self.get_section(id)?;
            let Some(slice) = off.checked_add(len).and_then(|end| whole.get(off..end)) else {
                w.u8(0);
                continue;
            };
            let (mut sr, base, mut secs) =
                (Reader::new(slice), whole.range.start + off, Vec::new());
            let mut ok = true;
            while !sr.at_end() {
                let (start, n) = (base + sr.pos() + 4, sr.blob().len());
                if !sr.ok() {
                    ok = false;
                    break;
                }
                secs.push(CacheSection {
                    bytes: Arc::clone(&whole.bytes),
                    range: start..start + n,
                });
            }
            if ok {
                w.u8(1);
                write_sections(&mut w, scope, secs, mask);
            } else {
                w.u8(0);
            }
        }
        Ok(w.bytes)
    }

    /// Serves `OP_BLOB_FREE`: drops backing allocations for the listed `BlobId`s.
    pub(crate) fn op_free(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_FREE request".to_owned());
        }
        self.free(&ids)?;
        Ok(Vec::new())
    }

    /// Serves batched `OP_BLOB_HASH`: `[count: u32, (id: u32, off: u32, len: u32)*]`
    /// -> `[Hash128 * count]`, hashing each slice in place without copying bytes
    /// and outside the arena lock.
    pub(crate) fn op_hash(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let items: Vec<(u32, usize, usize)> = (0..r.count())
            .map(|_| (r.u32(), r.u32() as usize, r.u32() as usize))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_HASH request".to_owned());
        }
        let held: Vec<(Blob, usize, usize)> = {
            let g = rlock(&self.state);
            items
                .into_iter()
                .map(|(id, off, len)| Ok((slot_of(&g, id)?, off, len)))
                .collect::<Result<_, String>>()?
        };
        let mut w = Writer {
            bytes: Vec::with_capacity(held.len() * 16),
        };
        for (blob, off, len) in held {
            let bytes = blob.as_bytes();
            let slice = if len == op::READ_ALL as usize {
                bytes.get(off..)
            } else {
                off.checked_add(len).and_then(|end| bytes.get(off..end))
            }
            .ok_or_else(|| format!("out-of-range slice {off}..+{len} in OP_BLOB_HASH"))?;
            w.hash(hd_base::hash128(slice));
        }
        Ok(w.bytes)
    }

    /// Serves batched `OP_BLOB_SCAN`: `[count: u32, (id: u32, prefix_len: u8)*]`.
    /// Scans `[n: u32, (prefix: prefix_len, len: u32, payload: len)*]` in place
    /// without copying payload bytes, returning `[ok: u8, (n: u32, (prefix, off: u32, len: u32)*)?]`.
    pub(crate) fn op_scan(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let items: Vec<(u32, usize)> = (0..r.count())
            .map(|_| (r.u32(), usize::from(r.u8())))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_SCAN request".to_owned());
        }
        let held: Vec<(Blob, usize)> = {
            let g = rlock(&self.state);
            items
                .into_iter()
                .map(|(id, pfx)| Ok((slot_of(&g, id)?, pfx)))
                .collect::<Result<_, String>>()?
        };
        let mut w = Writer::default();
        for (blob, pfx) in held {
            let bytes = blob.as_bytes();
            if bytes.is_empty() {
                w.u8(1);
                w.u32(0);
                continue;
            }
            let mut sr = Reader::new(bytes);
            let n = sr.count();
            let mut rows: Vec<(&[u8], u32, u32)> = Vec::with_capacity(n);
            let mut ok = sr.ok();
            for _ in 0..n {
                let Some(prefix) = bytes.get(sr.pos()..sr.pos().saturating_add(pfx)) else {
                    ok = false;
                    break;
                };
                sr.skip(pfx);
                let plen = sr.u32();
                let poff = u32_of(sr.pos());
                sr.skip(plen as usize);
                if !sr.ok() {
                    ok = false;
                    break;
                }
                rows.push((prefix, poff, plen));
            }
            if ok && sr.at_end() {
                w.u8(1);
                w.len_of(&rows);
                for (prefix, poff, plen) in rows {
                    w.bytes.extend_from_slice(prefix);
                    w.u32(poff);
                    w.u32(plen);
                }
            } else {
                w.u8(0);
            }
        }
        Ok(w.bytes)
    }
}

/// Registers `sections` zero-copy in `scope`'s arena in one lock, writing
/// `(id, len)` and, for bits set in `peek_mask`, `(nonzero, head[..min(len, 32)])`.
pub(crate) fn write_sections(
    w: &mut Writer,
    scope: &RunScope<'_>,
    sections: impl IntoIterator<Item = CacheSection>,
    peek_mask: u16,
) {
    let sections: Vec<_> = sections.into_iter().collect();
    let meta: Vec<_> = sections
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let head = (i < 16 && ((peek_mask >> i) & 1 != 0))
                .then(|| (s.iter().any(|&b| b != 0), s[..s.len().min(32)].to_vec()));
            (u32_of(s.len()), head)
        })
        .collect();
    let ids = scope.push_many_blobs(sections.into_iter().map(Some).collect());
    w.len_of(&ids);
    for (id, (len, head)) in ids.into_iter().zip(meta) {
        w.u32(id);
        w.u32(len);
        if let Some((nz, h)) = head {
            w.u8(u8::from(nz));
            w.blob(&h);
        }
    }
}

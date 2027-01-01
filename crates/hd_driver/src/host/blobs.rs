//! Zero-copy opaque byte-slice arena (`BlobArena`) for [`super::DriverHost`].
//!
//! `BlobId` is `u32` (`0` = canonical empty sentinel, `1..=N` = slot `id - 1`).
//! Any non-zero `BlobId` that was freed or never allocated is an error (never
//! silently treated as empty).
//!
//! Ownership & lifecycle of every blob kind in a run:
//! - Source texts (`Blob::Text`): shares `Texts`'s `Arc<str>` with zero byte
//!   copy; dropped when `HostKeep` drops at run end.
//! - Temporary records & packed rows: freed via `OP_BLOB_FREE` once consumed.
//! - Gathered write payloads (`GATHER_BLOB_IF_CHANGED`): freed atomically by
//!   `OP_CACHE_PUT(PUT_FROM_BLOBS | PUT_FREE_BLOBS)`.
//! - Fire-and-forget cache reads (`CACHE_INLINE`) & writes (without
//!   `PUT_KEEP_BLOBS`) and `KvBoard` claims: never enter `BlobArena`.
//! - Kept sections: shared zero-copy via `Arc<CacheSection>` across stages and
//!   post-run jobs, then dropped when `HostKeep` ends (zero cross-run
//!   retention).
//!
//! Cost: O(1) `push`, `get`, and `free`; allocations in `op_put` happen before
//! acquiring `wlock`; O(output bytes) `gather` (O(0) allocation when
//! `GATHER_BLOB_IF_CHANGED` sees no diff); O(sections) zero-copy `split`.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock, RwLock};

use hd_base::wire::{Reader, Writer};

use super::{op, rlock, wlock};
use crate::{CacheSection, u32_of};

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

    /// Without a look at the bytes: a section may be packed.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Section(s) => s.len(),
            Self::Text(t) => t.len(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `len` bytes at `at`, or none when it ends before they do. cost: of
    /// a packed section, the blocks that they are in.
    fn slice(&self, at: usize, len: usize) -> Option<Cow<'_, [u8]>> {
        let range = at..at.checked_add(len)?;
        match self {
            Self::Section(s) => s.read(range),
            Self::Text(t) => t.as_bytes().get(range).map(Cow::Borrowed),
        }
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

fn slot_of(slots: &[Option<Blob>], id: u32) -> Result<Blob, String> {
    if id == 0 {
        return Ok(Blob::Section(empty_section()));
    }
    slots
        .get(id as usize - 1)
        .and_then(Option::as_ref)
        .cloned()
        .ok_or_else(|| format!("a freed or unknown blob id {id}"))
}

/// Zero-copy opaque blob arena (`BlobId` 0 = empty, `1..=N` = `slots[id - 1]`).
#[derive(Default)]
pub struct BlobArena {
    slots: RwLock<Vec<Option<Blob>>>,
}

#[cfg(feature = "testing")]
impl Drop for BlobArena {
    fn drop(&mut self) {
        let total: usize = self
            .slots
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
            .flatten()
            .map(|b| b.owned_bytes())
            .sum();
        stats::sub(total);
    }
}

impl BlobArena {
    fn push_locked(g: &mut Vec<Option<Blob>>, blob: Blob) -> u32 {
        if blob.is_empty() {
            return 0;
        }
        #[cfg(feature = "testing")]
        stats::add(blob.owned_bytes());
        g.push(Some(blob));
        u32_of(g.len())
    }

    pub(crate) fn push(&self, section: CacheSection) -> u32 {
        if section.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.slots);
        Self::push_locked(&mut g, Blob::Section(section))
    }

    pub(crate) fn push_text(&self, text: Arc<str>) -> u32 {
        if text.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.slots);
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
        let mut g = wlock(&self.slots);
        secs.into_iter()
            .map(|s| s.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec))))
            .collect()
    }

    pub(crate) fn push_blobs(&self, blobs: Vec<Blob>) -> Vec<u32> {
        let mut g = wlock(&self.slots);
        blobs
            .into_iter()
            .map(|b| Self::push_locked(&mut g, b))
            .collect()
    }

    /// Reads the raw bytes of blob `id` (`0` = empty slice).
    pub fn read(&self, id: u32) -> Result<Vec<u8>, String> {
        Ok(self.get(id)?.as_bytes().to_vec())
    }

    /// Reads blob `id` as an `Arc<[u8]>`, sharing the allocation when whole.
    pub fn read_arc(&self, id: u32) -> Result<Arc<[u8]>, String> {
        Ok(self.get(id)?.into_section().into_arc())
    }

    #[cfg(feature = "testing")]
    pub(crate) fn live_count(&self) -> usize {
        rlock(&self.slots).iter().filter(|s| s.is_some()).count()
    }

    pub(crate) fn get(&self, id: u32) -> Result<Blob, String> {
        slot_of(&rlock(&self.slots), id)
    }

    /// Resolves `ids` under a single read lock and releases the lock before returning.
    pub(crate) fn get_many(&self, ids: &[u32]) -> Result<Vec<Blob>, String> {
        let g = rlock(&self.slots);
        ids.iter().map(|&id| slot_of(&g, id)).collect()
    }

    pub(crate) fn get_section(&self, id: u32) -> Result<CacheSection, String> {
        Ok(self.get(id)?.into_section())
    }

    /// Drops the backing `Arc` for each non-zero `id`. Rejects unknown or
    /// already-freed non-zero ids so double-free bugs abort cleanly.
    pub(crate) fn free(&self, ids: &[u32]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut dropped = Vec::with_capacity(ids.len());
        let mut g = wlock(&self.slots);
        for &id in ids {
            if id == 0 {
                continue;
            }
            let Some(slot) = g.get_mut(id as usize - 1) else {
                return Err(format!("a freed or unknown blob id {id}"));
            };
            let Some(blob) = slot.take() else {
                return Err(format!("a freed or unknown blob id {id}"));
            };
            #[cfg(feature = "testing")]
            stats::sub(blob.owned_bytes());
            dropped.push(blob);
        }
        drop(g);
        drop(dropped);
        Ok(())
    }

    /// Serves `OP_BLOB_PUT`: allocates all `Arc`s BEFORE locking `self.slots`,
    /// then locks once to push them.
    pub(crate) fn op_put(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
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

        let mut g = wlock(&self.slots);
        let ids: Vec<u32> = secs
            .into_iter()
            .map(|s| s.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec))))
            .collect();
        let packed_id = packed_sec.map_or(0, |sec| Self::push_locked(&mut g, Blob::Section(sec)));
        drop(g);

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
        if len == op::READ_LEN {
            return Ok(u32_of(blob.len()).to_le_bytes().to_vec());
        }
        let slice = match len {
            op::READ_ALL => blob.slice(off, blob.len().saturating_sub(off)),
            op::READ_LEN_PREFIXED => blob.slice(off, 4).and_then(|h| {
                let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
                blob.slice(off + 4, n)
            }),
            n => blob.slice(off, n as usize),
        };
        Ok(slice.unwrap_or_default().into_owned())
    }

    /// Serves `OP_BLOB_GATHER`: concatenates inline bytes, blobs, slices, and
    /// length-prefixed blobs with optional equality checks against an old blob.
    /// In `GATHER_BLOB_IF_CHANGED` mode, allocates nothing if unchanged.
    pub(crate) fn op_gather(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        enum Src<'a> {
            Inline(&'a [u8]),
            Blob(Blob),
            Slice(Blob, usize, usize),
        }
        impl Src<'_> {
            fn bytes(&self) -> Cow<'_, [u8]> {
                match self {
                    Self::Inline(b) => Cow::Borrowed(b),
                    Self::Blob(s) => Cow::Borrowed(s.as_bytes()),
                    Self::Slice(s, off, len) => s.slice(*off, *len).unwrap_or_default(),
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
        let g = rlock(&self.slots);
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
        crate::open_blocks(pieces.iter().filter_map(|(src, _)| match src {
            Src::Blob(Blob::Section(s)) => Some((s, 0..s.len())),
            Src::Slice(Blob::Section(s), at, len) => Some((s, *at..at.saturating_add(*len))),
            _ => None,
        }));
        let pieces: Vec<(Cow<'_, [u8]>, bool)> = (pieces
            .iter()
            .map(|(src, prefixed)| (src.bytes(), *prefixed)))
        .collect();
        let total: usize = (pieces.iter().map(|(b, p)| b.len() + usize::from(*p) * 4)).sum();
        let mut out = Writer {
            bytes: Vec::with_capacity(total),
        };
        for (bytes, prefixed) in &pieces {
            if *prefixed {
                out.blob(bytes);
            } else {
                out.bytes.extend_from_slice(bytes);
            }
        }
        if mode == op::GATHER_BYTES {
            return Ok(out.bytes);
        }
        let len = u32_of(out.bytes.len());
        let id = self.push(CacheSection::whole(out.bytes.into()));
        let mut w = Writer::default();
        w.u32(id);
        w.u32(len);
        w.u8(u8::from(changed));
        Ok(w.bytes)
    }

    /// Serves batched `OP_BLOB_SPLIT`: `[count: u32, (id: u32, off: u32, len: u32, mask: u16)*]`.
    /// Zero-copy splits length-prefixed sections inside each blob slice.
    pub(crate) fn op_split(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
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
        let wholes: Vec<CacheSection> = (items.iter())
            .map(|&(id, ..)| self.get_section(id))
            .collect::<Result<_, _>>()?;
        crate::open_blocks(
            wholes
                .iter()
                .zip(&items)
                .map(|(whole, &(_, off, len, _))| (whole, off..off.saturating_add(len))),
        );
        let mut w = Writer::default();
        for ((_, off, len, mask), whole) in items.into_iter().zip(wholes) {
            let Some(slice) = off.checked_add(len).and_then(|end| whole.get(off..end)) else {
                w.u8(0);
                continue;
            };
            let (mut sr, mut secs) = (Reader::new(slice), Vec::new());
            let mut ok = true;
            while !sr.at_end() {
                let (start, n) = (off + sr.pos() + 4, sr.blob().len());
                if !sr.ok() {
                    ok = false;
                    break;
                }
                secs.push(whole.slice(start..start + n));
            }
            if ok {
                w.u8(1);
                write_sections(&mut w, self, secs, mask);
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
            let g = rlock(&self.slots);
            items
                .into_iter()
                .map(|(id, off, len)| Ok((slot_of(&g, id)?, off, len)))
                .collect::<Result<_, String>>()?
        };
        let mut w = Writer {
            bytes: Vec::with_capacity(held.len() * 16),
        };
        for (blob, off, len) in held {
            let wanted = if len == op::READ_ALL as usize {
                blob.len().saturating_sub(off)
            } else {
                len
            };
            let slice = (blob.slice(off, wanted))
                .ok_or_else(|| format!("out-of-range slice {off}..+{len} in OP_BLOB_HASH"))?;
            w.hash(hd_base::hash128(&slice));
        }
        Ok(w.bytes)
    }

    /// Serves batched `OP_BLOB_SCAN`: `[count: u32, (id: u32, prefix_len: u8)*]`.
    /// Reads the table of `[n: u32, (prefix: prefix_len, head_len: u32, len:
    /// u32)*, head*, rest*]` and no more, returning `[ok: u8, (n: u32, (prefix,
    /// head_off: u32, head_len: u32, off: u32, len: u32)*)?]`.
    pub(crate) fn op_scan(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let items: Vec<(u32, usize)> = (0..r.count())
            .map(|_| (r.u32(), usize::from(r.u8())))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_SCAN request".to_owned());
        }
        let held: Vec<(Blob, usize)> = {
            let g = rlock(&self.slots);
            items
                .into_iter()
                .map(|(id, pfx)| Ok((slot_of(&g, id)?, pfx)))
                .collect::<Result<_, String>>()?
        };
        let mut w = Writer::default();
        for (blob, prefix) in &held {
            match scanned(blob, *prefix) {
                Some(rows) => {
                    w.u8(1);
                    w.bytes.extend_from_slice(&rows);
                }
                None => w.u8(0),
            }
        }
        Ok(w.bytes)
    }
}

/// The answer of [`BlobArena::op_scan`] about `blob`: none when its payloads do
/// not fill it. cost: its table, twice.
fn scanned(blob: &Blob, prefix: usize) -> Option<Vec<u8>> {
    if blob.is_empty() {
        return Some(vec![0; 4]);
    }
    let count = Reader::new(&blob.slice(0, 4)?).u32();
    let table = blob.slice(4, (count as usize).checked_mul(prefix + 8)?)?;
    let rows = || {
        table.chunks_exact(prefix + 8).map(|row| {
            let (prefix, lens) = row.split_at(prefix);
            let mut lens = Reader::new(lens);
            (prefix, lens.u32(), lens.u32())
        })
    };
    let heads: u64 = rows().map(|(_, head, _)| u64::from(head)).sum();
    let mut head_at = 4 + table.len() as u64;
    let mut at = head_at + heads;
    let all: u64 = rows().map(|(.., len)| u64::from(len)).sum();
    if at + all != blob.len() as u64 {
        return None;
    }
    let mut out = Writer::default();
    out.u32(count);
    for (prefix, head, len) in rows() {
        out.bytes.extend_from_slice(prefix);
        // In the blob, whose length is a u32.
        out.u32(u32::try_from(head_at).ok()?);
        out.u32(head);
        out.u32(u32::try_from(at).ok()?);
        out.u32(len);
        head_at += u64::from(head);
        at += u64::from(len);
    }
    Some(out.bytes)
}

/// Registers `sections` zero-copy in `blobs` in one lock, writing `(id, len)`
/// and, for bits set in `peek_mask`, `(nonzero, head[..min(len, 32)])`.
pub(crate) fn write_sections(
    w: &mut Writer,
    blobs: &BlobArena,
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
    let ids = blobs.push_many(sections.into_iter().map(Some).collect());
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

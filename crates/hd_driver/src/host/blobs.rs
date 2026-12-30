//! Zero-copy opaque byte-slice arena (`BlobArena`) for [`super::DriverHost`].
//!
//! `BlobId` is `u32` (`0` = empty, `1..=N` = slot `id - 1`). Payloads are stored
//! as [`CacheSection`] (`Arc<[u8]>` + byte range) so cache entries, split rows,
//! and gathered slices share backing allocations with zero copies across Wasm.
//! [`BlobArena::free`] drops backing `Arc`s to reclaim RSS between phases.
//!
//! Cost: O(1) `push`, `get`, and `free`; O(output bytes) `gather` (O(0)
//! allocation when `GATHER_BLOB_IF_CHANGED` sees no diff); O(sections) zero-copy
//! `split`.

use std::sync::{Arc, OnceLock, RwLock};

use hd_base::wire::{Reader, Writer};

use super::{op, rlock, wlock};
use crate::{CacheSection, u32_of};

pub(crate) fn empty_section() -> CacheSection {
    static EMPTY: OnceLock<Arc<[u8]>> = OnceLock::new();
    CacheSection::whole(Arc::clone(EMPTY.get_or_init(|| Arc::from(&[][..]))))
}

fn slot_of(slots: &[Option<CacheSection>], id: u32) -> CacheSection {
    id.checked_sub(1)
        .and_then(|i| slots.get(i as usize))
        .and_then(Option::as_ref)
        .cloned()
        .unwrap_or_else(empty_section)
}

/// Zero-copy opaque blob arena (`BlobId` 0 = empty, `1..=N` = `slots[id - 1]`).
#[derive(Default)]
pub(crate) struct BlobArena {
    slots: RwLock<Vec<Option<CacheSection>>>,
}

impl BlobArena {
    pub(crate) fn push(&self, section: CacheSection) -> u32 {
        if section.is_empty() {
            return 0;
        }
        let mut g = wlock(&self.slots);
        g.push(Some(section));
        u32_of(g.len())
    }

    pub(crate) fn push_bytes(&self, bytes: &[u8]) -> u32 {
        if bytes.is_empty() {
            0
        } else {
            self.push(CacheSection::whole(Arc::from(bytes)))
        }
    }

    pub(crate) fn get(&self, id: u32) -> CacheSection {
        slot_of(&rlock(&self.slots), id)
    }

    /// Drops the backing `Arc` for each valid non-zero `id` to reclaim memory.
    pub(crate) fn free(&self, ids: &[u32]) {
        let mut g = wlock(&self.slots);
        for &id in ids {
            if let Some(slot) = id.checked_sub(1).and_then(|i| g.get_mut(i as usize)) {
                *slot = None;
            }
        }
    }

    /// Serves `OP_BLOB_PUT`: stores `count` blobs and, when `pack != 0`, also
    /// packs them as a single length-prefixed row blob.
    pub(crate) fn op_put(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (pack, count) = (r.u8() != 0, r.count());
        let raw: Vec<&[u8]> = (0..count).map(|_| r.blob()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_PUT request".to_owned());
        }
        let mut g = wlock(&self.slots);
        let push_locked = |g: &mut Vec<Option<CacheSection>>, sec: CacheSection| -> u32 {
            if sec.is_empty() {
                return 0;
            }
            g.push(Some(sec));
            u32_of(g.len())
        };
        let ids: Vec<u32> = raw
            .iter()
            .map(|&b| push_locked(&mut g, CacheSection::whole(Arc::from(b))))
            .collect();
        let (packed_id, packed_len) = if pack {
            let mut pw = Writer {
                bytes: Vec::with_capacity(raw.iter().map(|b| 4 + b.len()).sum()),
            };
            for b in &raw {
                pw.blob(b);
            }
            let len = u32_of(pw.bytes.len());
            (
                push_locked(&mut g, CacheSection::whole(pw.bytes.into())),
                len,
            )
        } else {
            (0, 0)
        };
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
        let sec = self.get(id);
        let slice = match len {
            op::READ_ALL => sec.get(off..),
            op::READ_LEN_PREFIXED => sec.get(off..off.saturating_add(4)).and_then(|h| {
                let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
                sec.get(off + 4..off.saturating_add(4).saturating_add(n))
            }),
            n => sec.get(off..off.saturating_add(n as usize)),
        };
        Ok(slice.unwrap_or_default().to_vec())
    }

    /// Serves `OP_BLOB_GATHER`: concatenates inline bytes, blobs, slices, and
    /// length-prefixed blobs with optional equality checks against an old blob.
    /// In `GATHER_BLOB_IF_CHANGED` mode, allocates nothing if unchanged.
    pub(crate) fn op_gather(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        enum Src<'a> {
            Inline(&'a [u8]),
            Blob(CacheSection),
            Slice(CacheSection, usize, usize),
        }
        impl Src<'_> {
            fn bytes(&self) -> &[u8] {
                match self {
                    Self::Inline(b) => b,
                    Self::Blob(s) => s,
                    Self::Slice(s, off, len) => {
                        s.get(*off..off.saturating_add(*len)).unwrap_or(&[])
                    }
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
                op::PIECE_BLOB => pieces.push((Src::Blob(slot_of(&g, r.u32())), false)),
                op::PIECE_LEN_BLOB => pieces.push((Src::Blob(slot_of(&g, r.u32())), true)),
                op::PIECE_SLICE => {
                    let (id, off, len) = (r.u32(), r.u32() as usize, r.u32() as usize);
                    pieces.push((Src::Slice(slot_of(&g, id), off, len), false));
                }
                op::PIECE_BLOB_EQ => {
                    let (id, old_id, old_off, old_len) =
                        (r.u32(), r.u32(), r.u32() as usize, r.u32() as usize);
                    let built = slot_of(&g, id);
                    if !changed {
                        changed = old_id == 0
                            || slot_of(&g, old_id).get(old_off..old_off.saturating_add(old_len))
                                != Some(&*built);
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
        let id = self.push(CacheSection::whole(out.bytes.into()));
        let mut w = Writer::default();
        w.u32(id);
        w.u32(len);
        w.u8(u8::from(changed));
        Ok(w.bytes)
    }

    /// Serves `OP_BLOB_SPLIT`: zero-copy splits length-prefixed sections inside
    /// `slots[id][off..off+len]` with optional 32-byte head peeks.
    pub(crate) fn op_split(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (id, off, len) = (r.u32(), r.u32() as usize, r.u32() as usize);
        let mask = u16::from_le_bytes([r.u8(), r.u8()]);
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_SPLIT request".to_owned());
        }
        let whole = self.get(id);
        let Some(slice) = off.checked_add(len).and_then(|end| whole.get(off..end)) else {
            return Ok(vec![0]);
        };
        let (mut sr, base, mut secs) = (Reader::new(slice), whole.range.start + off, Vec::new());
        while !sr.at_end() {
            let (start, n) = (base + sr.pos() + 4, sr.blob().len());
            if !sr.ok() {
                return Ok(vec![0]);
            }
            secs.push(CacheSection {
                bytes: Arc::clone(&whole.bytes),
                range: start..start + n,
            });
        }
        let mut w = Writer::default();
        w.u8(1);
        write_sections(&mut w, self, secs, mask);
        Ok(w.bytes)
    }

    /// Serves `OP_BLOB_FREE`: drops backing allocations for the listed `BlobId`s.
    pub(crate) fn op_free(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let ids: Vec<u32> = (0..r.count()).map(|_| r.u32()).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_BLOB_FREE request".to_owned());
        }
        self.free(&ids);
        Ok(Vec::new())
    }
}

/// Registers `sections` zero-copy in `blobs`, writing `(id, len)` and, for bits
/// set in `peek_mask`, `(nonzero, head[..min(len, 32)])`.
pub(crate) fn write_sections(
    w: &mut Writer,
    blobs: &BlobArena,
    sections: impl IntoIterator<Item = CacheSection>,
    peek_mask: u16,
) {
    let sections: Vec<_> = sections.into_iter().collect();
    w.len_of(&sections);
    for (i, s) in sections.into_iter().enumerate() {
        let len = u32_of(s.len());
        let head = (i < 16 && ((peek_mask >> i) & 1 != 0))
            .then(|| (s.iter().any(|&b| b != 0), s[..s.len().min(32)].to_vec()));
        w.u32(blobs.push(s));
        w.u32(len);
        if let Some((nz, h)) = head {
            w.u8(u8::from(nz));
            w.blob(&h);
        }
    }
}

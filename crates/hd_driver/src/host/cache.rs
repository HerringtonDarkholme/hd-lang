//! Domain-agnostic cache store operations (`OP_CACHE_GET`, `OP_CACHE_PUT`,
//! `OP_CACHE_ABANDON`) over [`hd_cache::CacheStore`] and [`BlobArena`].
//!
//! Entry kinds are addressed directly by [`EntryKind::ALL`] discriminant index
//! (plus [`op::CACHE_RAW`] for raw chunked `CachePlace` entries), so adding a
//! new entry kind requires zero changes here. Supports batched parallel
//! `sched::par_map` lookups, zero-copy `BlobArena` handles or `CACHE_INLINE`
//! byte replies, RAII [`Owed`] miss guards, and zero-copy puts from `BlobArena`.

use std::sync::{Arc, Mutex};

use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_base::{Hash128, SliceSort as _};
use hd_cache::{CacheStore, EntryKind};

use super::blobs::{Blob, BlobArena, write_sections};
use super::op;
use crate::toolchains::Toolchains;
use crate::values::CachePlace;
use crate::{CacheSection, Counters, lock};

/// A claimed miss the job still owes a put: dropping it abandons the claim
/// (a no-op once the entry has been put).
#[must_use = "dropping the guard ends the claim before the put"]
pub(crate) struct Owed<'s> {
    pub(crate) store: &'s dyn CacheStore,
    pub(crate) kind: EntryKind,
    pub(crate) key: Hash128,
}

impl Drop for Owed<'_> {
    fn drop(&mut self) {
        self.store.abandon(self.kind, &self.key);
    }
}

fn entry_kind(tag: u8) -> Result<EntryKind, String> {
    EntryKind::ALL
        .get(usize::from(tag))
        .copied()
        .ok_or_else(|| format!("an unknown cache entry kind {tag}"))
}

fn write_inline_sections(w: &mut Writer, sections: &[CacheSection]) {
    w.len_of(sections);
    for s in sections {
        w.blob(s);
    }
}

/// Writes `sections` where indices with bit `i` set in `inline_mask` are
/// written inline (zero `BlobArena` slots) and all others are pushed zero-copy
/// to `blobs` as `(id: u32, len: u32)`.
fn write_masked_sections(
    w: &mut Writer,
    blobs: &BlobArena,
    sections: Vec<CacheSection>,
    inline_mask: u16,
) {
    let mut to_push = Vec::new();
    let mut is_inline = Vec::with_capacity(sections.len());
    for (i, s) in sections.iter().enumerate() {
        let inline = i < 16 && ((inline_mask >> i) & 1 != 0);
        is_inline.push(inline);
        if !inline {
            to_push.push(Some(s.clone()));
        }
    }
    let ids = blobs.push_many(to_push);
    let mut id_iter = ids.into_iter();
    w.len_of(&sections);
    for (s, inline) in sections.into_iter().zip(is_inline) {
        if inline {
            w.blob(&s);
        } else {
            w.u32(id_iter.next().unwrap_or(0));
            w.u32(crate::u32_of(s.len()));
        }
    }
}

/// Serves `OP_CACHE_GET` for any `EntryKind` (`0..EntryKind::ALL.len()`) or
/// `CACHE_RAW` (`0xFF`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn op_get<'s>(
    store: &'s dyn CacheStore,
    toolchains: &Toolchains,
    blobs: &BlobArena,
    counters: Option<&Mutex<Box<Counters>>>,
    owed: &mut Vec<Owed<'s>>,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    let (kind_tag, flags) = (r.u8(), r.u8());
    let mask = u16::from_le_bytes([r.u8(), r.u8()]);
    let keys: Vec<Hash128> = (0..r.count()).map(|_| r.hash()).collect();
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_CACHE_GET request".to_owned());
    }
    let inline = flags & op::CACHE_INLINE != 0;
    let inline_mask = flags & op::CACHE_INLINE_MASK != 0;
    let mut w = Writer::default();
    if kind_tag == op::CACHE_RAW {
        let toolchain = toolchains.makes(EntryKind::Depfiles);
        let mut kept_ids = Vec::new();
        for key in keys {
            if let Some(sec) = CachePlace::new(toolchain, key, false).held(store) {
                w.u8(1);
                if inline && inline_mask {
                    w.u32(1);
                    w.blob(&sec);
                    if (mask & 1) != 0 {
                        kept_ids.push(blobs.push(sec));
                    }
                } else if inline {
                    write_inline_sections(&mut w, &[sec]);
                } else if inline_mask {
                    write_masked_sections(&mut w, blobs, vec![sec], mask);
                } else {
                    write_sections(&mut w, blobs, [sec], mask);
                }
            } else {
                w.u8(0);
            }
        }
        if inline && inline_mask {
            for id in &kept_ids {
                w.u32(*id);
            }
            w.len_of(&kept_ids);
        }
        return Ok(w.bytes);
    }
    let kind = entry_kind(kind_tag)?;
    let toolchain = toolchains.makes(kind);
    let (owe, count_lookups, parallel) = (
        flags & op::CACHE_OWE != 0,
        flags & op::CACHE_COUNT != 0,
        flags & op::CACHE_PARALLEL != 0,
    );
    let fetch = |key: &Hash128| {
        let bytes = store.get(kind, key)?;
        let sections = crate::cache_sections(&bytes, *key, toolchain)?;
        // Those that the answer has are unpacked here, where several threads
        // are at it.
        for (i, section) in sections.iter().enumerate() {
            if inline || inline_mask && i < 16 && ((mask >> i) & 1 != 0) {
                section.backing();
            }
        }
        Some(sections)
    };
    let results: Vec<Option<Vec<CacheSection>>> = if parallel && keys.len() > 1 {
        crate::sched::par_map(&keys, fetch)
    } else {
        keys.iter().map(fetch).collect()
    };

    // Pre-size output buffer and batch all `BlobArena` insertions under one lock.
    let mut exact_bytes = keys.len();
    let mut batch_blobs: Vec<Option<CacheSection>> = Vec::new();
    for secs in results.iter().flatten() {
        exact_bytes += 4;
        if inline && inline_mask {
            for (i, s) in secs.iter().enumerate() {
                exact_bytes += 4 + s.len();
                if i < 16 && ((mask >> i) & 1 != 0) {
                    batch_blobs.push(Some(s.clone()));
                }
            }
        } else if inline {
            for s in secs {
                exact_bytes += 4 + s.len();
            }
        } else if inline_mask {
            for (i, s) in secs.iter().enumerate() {
                let is_in = i < 16 && ((mask >> i) & 1 != 0);
                if is_in {
                    exact_bytes += 4 + s.len();
                } else {
                    exact_bytes += 8;
                    batch_blobs.push(Some(s.clone()));
                }
            }
        }
    }
    if inline && inline_mask {
        exact_bytes += 4 + batch_blobs.len() * 4;
    }
    w.bytes.reserve_exact(exact_bytes);
    let kept_ids = if batch_blobs.is_empty() {
        Vec::new()
    } else {
        blobs.push_many(batch_blobs)
    };
    let mut mask_ids = if !inline && inline_mask {
        kept_ids.iter().copied()
    } else {
        [].iter().copied()
    };

    let (mut hits, mut misses) = (0usize, 0usize);
    for (key, secs) in keys.into_iter().zip(results) {
        if let Some(secs) = secs {
            hits += 1;
            w.u8(1);
            if inline {
                write_inline_sections(&mut w, &secs);
            } else if inline_mask {
                w.len_of(&secs);
                for (i, s) in secs.iter().enumerate() {
                    if i < 16 && ((mask >> i) & 1 != 0) {
                        w.blob(s);
                    } else {
                        w.u32(mask_ids.next().unwrap_or(0));
                        w.u32(crate::u32_of(s.len()));
                    }
                }
            } else {
                write_sections(&mut w, blobs, secs, mask);
            }
        } else {
            misses += 1;
            if owe {
                owed.push(Owed { store, kind, key });
            } else {
                store.abandon(kind, &key);
            }
            w.u8(0);
        }
    }
    if inline && inline_mask {
        for &id in &kept_ids {
            w.u32(id);
        }
        w.len_of(&kept_ids);
    }
    if count_lookups {
        add(Counter::EntryLookups, (hits + misses) as u64);
        if let Some(counters) = counters {
            let mut c = lock(counters);
            if hits > 0 {
                *c.hits.entry(kind.as_str()).or_default() += hits;
            }
            if misses > 0 {
                *c.misses.entry(kind.as_str()).or_default() += misses;
            }
        }
    }
    Ok(w.bytes)
}

/// Serves `OP_CACHE_PUT` for any `EntryKind` or `CACHE_RAW`, accepting inline
/// payloads, zero-copy `BlobId`s, or batched mixed entries (`PUT_BATCH` /
/// `PUT_MIXED`). Only registers inline payloads in `BlobArena` when
/// `PUT_KEEP_BLOBS` is set.
pub(crate) fn op_put(
    store: &dyn CacheStore,
    toolchains: &Toolchains,
    blobs: &BlobArena,
    should_stop: bool,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    let (kind_tag, flags) = (r.u8(), r.u8());
    let from_blobs = flags & op::PUT_FROM_BLOBS != op::PUT_INLINE;
    let free_blobs = flags & op::PUT_FREE_BLOBS != 0;
    let keep_blobs = flags & op::PUT_KEEP_BLOBS != 0;
    if flags & op::PUT_BATCH != 0 {
        enum Sec<'a> {
            Inline(&'a [u8]),
            Blob(u32),
            Slice(u32, usize, usize),
        }
        enum HeldSec<'a> {
            Inline(&'a [u8]),
            Blob(Blob),
            Slice(Blob, usize, usize),
        }
        impl HeldSec<'_> {
            fn bytes(&self) -> &[u8] {
                match self {
                    Self::Inline(b) => b,
                    Self::Blob(b) => b.as_bytes(),
                    Self::Slice(b, off, len) => &b.as_bytes()[*off..*off + *len],
                }
            }
        }
        let kind = entry_kind(kind_tag)?;
        let toolchain = toolchains.makes(kind);
        let mixed = flags & op::PUT_MIXED != 0;
        let entry_count = r.count();
        let mut raw_entries: Vec<(Hash128, Vec<Sec<'_>>)> = Vec::with_capacity(entry_count);
        for _ in 0..entry_count {
            let key = r.hash();
            let sc = r.count();
            let mut secs = Vec::with_capacity(sc);
            for _ in 0..sc {
                if mixed {
                    match r.u8() {
                        op::MIXED_INLINE => secs.push(Sec::Inline(r.blob())),
                        op::MIXED_BLOB => secs.push(Sec::Blob(r.u32())),
                        op::MIXED_SLICE => {
                            secs.push(Sec::Slice(r.u32(), r.u32() as usize, r.u32() as usize));
                        }
                        other => {
                            return Err(format!("an unknown OP_CACHE_PUT section tag {other}"));
                        }
                    }
                } else if from_blobs {
                    secs.push(Sec::Blob(r.u32()));
                } else {
                    secs.push(Sec::Inline(r.blob()));
                }
            }
            raw_entries.push((key, secs));
        }
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CACHE_PUT request".to_owned());
        }
        let mut to_free = Vec::new();
        let mut entries: Vec<(Hash128, Vec<HeldSec<'_>>)> = Vec::with_capacity(raw_entries.len());
        for (key, secs) in raw_entries {
            let mut held = Vec::with_capacity(secs.len());
            for s in secs {
                match s {
                    Sec::Inline(b) => held.push(HeldSec::Inline(b)),
                    Sec::Blob(id) => {
                        held.push(HeldSec::Blob(blobs.get(id)?));
                        if free_blobs && id != 0 {
                            to_free.push(id);
                        }
                    }
                    Sec::Slice(id, off, len) => {
                        let blob = blobs.get(id)?;
                        if off
                            .checked_add(len)
                            .is_none_or(|end| end > blob.as_bytes().len())
                        {
                            return Err(format!(
                                "out-of-range slice {off}..+{len} for blob {id} in OP_CACHE_PUT"
                            ));
                        }
                        held.push(HeldSec::Slice(blob, off, len));
                        if free_blobs && id != 0 {
                            to_free.push(id);
                        }
                    }
                }
            }
            entries.push((key, held));
        }
        let write_one = |(key, secs): &(Hash128, Vec<HeldSec<'_>>)| {
            if should_stop {
                store.abandon(kind, key);
            } else {
                let refs: Vec<(u16, u32, &[u8])> = secs
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (u16::try_from(i).unwrap_or(u16::MAX), 0, s.bytes()))
                    .collect();
                store.put(
                    kind,
                    key,
                    &hd_cache::encode_entry(kind, crate::LAYOUT, *key, toolchain, 0, &refs),
                );
            }
        };
        if entries.len() > 1 {
            crate::sched::par_map(&entries, write_one);
        } else {
            for e in &entries {
                write_one(e);
            }
        }
        drop(entries);
        if !to_free.is_empty() {
            to_free.sort_stable();
            to_free.dedup();
            blobs.free(&to_free)?;
        }
        return Ok(Vec::new());
    }
    let (key, count) = (r.hash(), r.count());
    let (ids, inline): (Vec<u32>, Vec<&[u8]>) = if from_blobs {
        ((0..count).map(|_| r.u32()).collect(), Vec::new())
    } else {
        (Vec::new(), (0..count).map(|_| r.blob()).collect())
    };
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_CACHE_PUT request".to_owned());
    }

    if kind_tag == op::CACHE_RAW {
        let toolchain = toolchains.makes(EntryKind::Depfiles);
        if from_blobs {
            let first = ids.first().map(|&id| blobs.get(id)).transpose()?;
            if !should_stop {
                CachePlace::new(toolchain, key, false)
                    .write(store, first.as_ref().map_or(&[], Blob::as_bytes));
            }
            drop(first);
            if free_blobs {
                blobs.free(&ids)?;
            }
        } else if !should_stop {
            CachePlace::new(toolchain, key, false)
                .write(store, inline.first().copied().unwrap_or(&[]));
        }
        return Ok(Vec::new());
    }

    let kind = entry_kind(kind_tag)?;
    let toolchain = toolchains.makes(kind);
    let put_entry = |slices: &[&[u8]]| {
        if should_stop {
            store.abandon(kind, &key);
        } else {
            let refs: Vec<(u16, u32, &[u8])> = slices
                .iter()
                .enumerate()
                .map(|(i, &b)| (u16::try_from(i).unwrap_or(u16::MAX), 0, b))
                .collect();
            store.put(
                kind,
                &key,
                &hd_cache::encode_entry(kind, crate::LAYOUT, key, toolchain, 0, &refs),
            );
        }
    };
    if from_blobs {
        let held: Vec<Blob> = ids
            .iter()
            .map(|&id| blobs.get(id))
            .collect::<Result<_, _>>()?;
        let slices: Vec<&[u8]> = held.iter().map(Blob::as_bytes).collect();
        put_entry(&slices);
        drop(held);
        if free_blobs {
            blobs.free(&ids)?;
        }
        return Ok(Vec::new());
    }

    put_entry(&inline);
    if !keep_blobs {
        return Ok(Vec::new());
    }
    // Allocate Arcs before locking `blobs`.
    let secs: Vec<Option<CacheSection>> = inline
        .iter()
        .map(|&b| (!b.is_empty()).then(|| CacheSection::whole(Arc::from(b))))
        .collect();
    let out_ids = blobs.push_many(secs);
    let mut w = Writer::default();
    w.len_of(&out_ids);
    for id in out_ids {
        w.u32(id);
    }
    Ok(w.bytes)
}

/// Serves `OP_CACHE_ABANDON`: explicitly releases a claimed cache miss.
pub(crate) fn op_abandon(store: &dyn CacheStore, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (kind_tag, key) = (r.u8(), r.hash());
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_CACHE_ABANDON request".to_owned());
    }
    store.abandon(entry_kind(kind_tag)?, &key);
    Ok(Vec::new())
}

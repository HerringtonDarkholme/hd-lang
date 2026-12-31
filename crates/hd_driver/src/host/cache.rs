//! Domain-agnostic cache store operations (`OP_CACHE_GET`, `OP_CACHE_PUT`,
//! `OP_CACHE_ABANDON`) over [`hd_cache::CacheStore`] and [`BlobArena`].
//!
//! Entry kinds are addressed directly by [`EntryKind::ALL`] discriminant index
//! (plus [`op::CACHE_RAW`] for raw chunked `CachePlace` entries), so adding a
//! new entry kind requires zero changes here. Supports batched parallel
//! `sched::par_map` lookups, zero-copy `BlobArena` handles or `CACHE_INLINE`
//! byte replies, RAII [`Owed`] miss guards, and zero-copy puts from `BlobArena`.

use std::sync::{Arc, Mutex};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_base::work::{Counter, add};
use hd_cache::{CacheStore, EntryKind};

use super::blobs::{Blob, BlobArena, write_sections};
use super::op;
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

/// Serves `OP_CACHE_GET` for any `EntryKind` (`0..EntryKind::ALL.len()`) or
/// `CACHE_RAW` (`0xFF`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn op_get<'s>(
    store: &'s dyn CacheStore,
    toolchain: Hash128,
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
    let mut w = Writer::default();
    if kind_tag == op::CACHE_RAW {
        for key in keys {
            if let Some(sec) = CachePlace::new(toolchain, key, false).held(store) {
                w.u8(1);
                if inline {
                    write_inline_sections(&mut w, &[sec]);
                } else {
                    write_sections(&mut w, blobs, [sec], mask);
                }
            } else {
                w.u8(0);
            }
        }
        return Ok(w.bytes);
    }
    let kind = entry_kind(kind_tag)?;
    let (owe, count_lookups, parallel) = (
        flags & op::CACHE_OWE != 0,
        flags & op::CACHE_COUNT != 0,
        flags & op::CACHE_PARALLEL != 0,
    );
    let fetch = |key: &Hash128| {
        store
            .get(kind, key)
            .and_then(|b| crate::cache_sections(&b, *key, toolchain))
    };
    let results: Vec<Option<Vec<CacheSection>>> = if parallel && keys.len() > 1 {
        crate::sched::par_map(&keys, fetch)
    } else {
        keys.iter().map(fetch).collect()
    };

    let (mut hits, mut misses) = (0usize, 0usize);
    for (key, secs) in keys.into_iter().zip(results) {
        if let Some(secs) = secs {
            hits += 1;
            w.u8(1);
            if inline {
                write_inline_sections(&mut w, &secs);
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
/// payloads or zero-copy `BlobId`s. Only registers inline payloads in
/// `BlobArena` when `PUT_KEEP_BLOBS` is set.
pub(crate) fn op_put(
    store: &dyn CacheStore,
    toolchain: Hash128,
    blobs: &BlobArena,
    should_stop: bool,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    let (kind_tag, flags, key, count) = (r.u8(), r.u8(), r.hash(), r.count());
    let from_blobs = flags & op::PUT_FROM_BLOBS != op::PUT_INLINE;
    let free_blobs = flags & op::PUT_FREE_BLOBS != 0;
    let keep_blobs = flags & op::PUT_KEEP_BLOBS != 0;
    let (ids, inline): (Vec<u32>, Vec<&[u8]>) = if from_blobs {
        ((0..count).map(|_| r.u32()).collect(), Vec::new())
    } else {
        (Vec::new(), (0..count).map(|_| r.blob()).collect())
    };
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_CACHE_PUT request".to_owned());
    }

    if kind_tag == op::CACHE_RAW {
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

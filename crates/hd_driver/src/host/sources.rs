//! Domain-agnostic source-set access (`OP_SRC_*`) for [`super::DriverHost`].
//!
//! All source sets (initial host sets and dynamically registered in-memory or
//! overlaid sets via `OP_SRC_MEM`) are addressed uniformly by `set_id: u32`,
//! with optional per-[`RunScope`] logical-to-physical mapping so scoped
//! sub-runs bind independent source sets without mutating shared state.
//! Scoped `OP_SRC_MEM` sets are freed and recycled when their `RunScope` ends.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_project::{MemorySources, SourceEntry, SourceSet, content_stamp};

use super::{RunScope, op, rlock, wlock};
use crate::texts::TextOrigin;
use crate::{Texts, u32_of};

#[derive(Clone)]
enum SourceSlot<'a> {
    Borrowed(&'a dyn SourceSet),
    Owned(Arc<dyn SourceSet + Send + Sync + 'a>),
}

impl<'a> SourceSlot<'a> {
    fn as_ref(&self) -> &dyn SourceSet {
        match self {
            Self::Borrowed(s) => *s,
            Self::Owned(s) => &**s,
        }
    }

    fn to_origin(&self) -> TextOrigin<'a> {
        match self {
            Self::Borrowed(s) => TextOrigin::Set(*s),
            Self::Owned(s) => TextOrigin::Owned(Arc::clone(s)),
        }
    }
}

/// Owned overlay applying in-memory edits over a borrowed or owned base set.
struct MemOverlay<'a> {
    base: SourceSlot<'a>,
    edits: BTreeMap<String, (Arc<[u8]>, Hash128)>,
    identity: Option<Hash128>,
}

impl SourceSet for MemOverlay<'_> {
    fn has_read_errors(&self) -> bool {
        self.base.as_ref().has_read_errors()
    }

    fn read_error(&self) -> Option<String> {
        self.base.as_ref().read_error()
    }

    fn list(&self) -> Vec<SourceEntry> {
        let mut merged: BTreeMap<String, Hash128> = self
            .base
            .as_ref()
            .list()
            .into_iter()
            .map(|e| (e.path, e.stamp))
            .collect();
        for (path, (_, stamp)) in &self.edits {
            merged.insert(path.clone(), *stamp);
        }
        merged
            .into_iter()
            .map(|(path, stamp)| SourceEntry { path, stamp })
            .collect()
    }

    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        if let Some((bytes, _)) = self.edits.get(path) {
            return Some(Arc::clone(bytes));
        }
        self.base.as_ref().read(path)
    }

    fn precomputed_skim(&self, path: &str) -> Option<&[u8]> {
        if self.edits.contains_key(path) {
            return None;
        }
        self.base.as_ref().precomputed_skim(path)
    }

    fn identity(&self) -> Option<Hash128> {
        self.identity.or_else(|| self.base.as_ref().identity())
    }

    fn partial(&self) -> bool {
        self.base.as_ref().partial()
    }

    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        let base = self.base.as_ref().detach()?;
        let mut copy = MemorySources::default();
        for e in base.list() {
            if !self.edits.contains_key(&e.path)
                && let Some(bytes) = base.read(&e.path)
            {
                copy.insert(&e.path, &String::from_utf8_lossy(&bytes));
            }
        }
        for (path, (bytes, _)) in &self.edits {
            copy.insert(path, &String::from_utf8_lossy(bytes));
        }
        Some(Arc::new(copy))
    }
}

struct SetsTable<'a> {
    slots: Vec<Option<SourceSlot<'a>>>,
    listed: Vec<Vec<SourceEntry>>,
    free_list: Vec<usize>,
    live: usize,
}

/// Host-wide source-set table with thread-safe dynamic registration (`OP_SRC_MEM`)
/// and scoped reclamation.
pub(crate) struct SourceState<'a> {
    table: RwLock<SetsTable<'a>>,
}

impl<'a> SourceState<'a> {
    pub(crate) fn new(sets: Vec<&'a dyn SourceSet>, listed: Vec<Vec<SourceEntry>>) -> Self {
        let live = sets.len();
        let mut listed = listed;
        listed.resize_with(live, Vec::new);
        let slots = sets
            .into_iter()
            .map(|s| Some(SourceSlot::Borrowed(s)))
            .collect();
        Self {
            table: RwLock::new(SetsTable {
                slots,
                listed,
                free_list: Vec::new(),
                live,
            }),
        }
    }

    /// Number of currently live source sets (initial + active `OP_SRC_MEM` sets).
    #[cfg(feature = "testing")]
    pub(crate) fn live_count(&self) -> usize {
        rlock(&self.table).live
    }

    /// Resolves every physical `set_id` in `ids` to verify it is currently live.
    pub(crate) fn validate_sets(&self, ids: &[usize]) -> Result<(), String> {
        let g = rlock(&self.table);
        for &id in ids {
            if g.slots.get(id).and_then(Option::as_ref).is_none() {
                return Err(format!("an unknown source set id {id}"));
            }
        }
        Ok(())
    }

    /// Drops and recycles physical `OP_SRC_MEM` set ids created inside an ended `RunScope`.
    pub(crate) fn free_sets(&self, ids: &[usize]) {
        if ids.is_empty() {
            return;
        }
        let mut dropped = Vec::with_capacity(ids.len());
        let mut g = wlock(&self.table);
        for &id in ids {
            if let Some(slot) = g.slots.get_mut(id)
                && let Some(prev) = slot.take()
            {
                g.listed[id] = Vec::new();
                g.free_list.push(id);
                g.live -= 1;
                dropped.push(prev);
            }
        }
        drop(g);
        drop(dropped);
    }

    /// Serves `OP_SRC_MEM` (coordinator-only): registers a fresh in-memory
    /// `MemorySources` (`base_set == u32::MAX`) or an overlay over an existing
    /// set, returning `[phys_set_id, has_id, id?, file_count, (path, stamp)*]`.
    pub(crate) fn op_mem(
        &self,
        scope: &RunScope<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let base_raw = r.u32();
        let name = (r.u8() != 0).then(|| r.str().to_owned());
        let count = r.count();
        let mut files: Vec<(&str, &str)> = Vec::with_capacity(count);
        for _ in 0..count {
            files.push((r.str(), r.str()));
        }
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_MEM request".to_owned());
        }
        let slot: SourceSlot<'a> = if base_raw == u32::MAX {
            let mut mem = match name.as_deref() {
                Some(n) => MemorySources::named(n),
                None => MemorySources::default(),
            };
            for (path, text) in files {
                mem.insert(path, text);
            }
            SourceSlot::Owned(Arc::new(mem))
        } else {
            let phys = scope.resolve_set(base_raw as usize);
            let base = rlock(&self.table)
                .slots
                .get(phys)
                .and_then(Option::as_ref)
                .cloned()
                .ok_or_else(|| format!("an out-of-range base set_id {base_raw} in OP_SRC_MEM"))?;
            let identity = name.as_deref().map(|n| {
                let mut h = hd_base::StableHasher::new("memory-sources");
                h.str(n);
                h.finish()
            });
            let mut edits = BTreeMap::new();
            for (path, text) in files {
                let bytes: Arc<[u8]> = Arc::from(text.as_bytes());
                let stamp = content_stamp(&bytes);
                edits.insert(path.to_owned(), (bytes, stamp));
            }
            SourceSlot::Owned(Arc::new(MemOverlay {
                base,
                edits,
                identity,
            }))
        };
        let identity = slot.as_ref().identity();
        let entries = slot.as_ref().list();

        let set_id = {
            let mut g = wlock(&self.table);
            g.live += 1;
            if let Some(id) = g.free_list.pop() {
                g.slots[id] = Some(slot);
                g.listed[id].clone_from(&entries);
                id
            } else {
                let id = g.slots.len();
                g.slots.push(Some(slot));
                g.listed.push(entries.clone());
                id
            }
        };
        scope.track_set(set_id);

        let mut w = Writer::default();
        w.u32(u32_of(set_id));
        if let Some(id) = identity {
            w.u8(1);
            w.hash(id);
        } else {
            w.u8(0);
        }
        w.len_of(&entries);
        for e in &entries {
            w.str(&e.path);
            w.hash(e.stamp);
        }
        Ok(w.bytes)
    }

    /// Serves `OP_SRC_BIND` (coordinator-only): binds module indices `0..n` in
    /// `scope` to `(logical_set_id, entry_idx)` pairs and initializes
    /// `scope.texts` and `scope.text_blobs` once for this run scope.
    pub(crate) fn op_bind(
        &self,
        scope: &RunScope<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let pairs: Vec<(usize, usize)> = (0..r.count())
            .map(|_| (r.u32() as usize, r.u32() as usize))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_BIND request".to_owned());
        }
        let g = rlock(&self.table);
        let mut sources: Vec<(u16, String)> = Vec::with_capacity(pairs.len());
        for (logical_p, at) in pairs {
            let phys_p = scope.resolve_set(logical_p);
            if let Ok(p16) = u16::try_from(phys_p)
                && let Some(entry) = g.listed.get(phys_p).and_then(|l| l.get(at))
            {
                sources.push((p16, entry.path.clone()));
            }
        }
        let origins: Vec<TextOrigin<'a>> = g
            .slots
            .iter()
            .map(|slot| {
                slot.as_ref()
                    .map_or(TextOrigin::Gone, SourceSlot::to_origin)
            })
            .collect();
        drop(g);

        let n = sources.len();
        let _ = scope.texts.set(Texts::lazy_origins(&sources, origins));
        let _ = scope
            .text_blobs
            .set((0..n).map(|_| OnceLock::new()).collect());
        Ok(Vec::new())
    }

    /// Serves `OP_SRC_LIST`: `[has_id: u8, (id: hash)?, count: u32, path*]`.
    pub(crate) fn op_list(
        &self,
        scope: &RunScope<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let logical = r.u32() as usize;
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_LIST request".to_owned());
        }
        let phys = scope.resolve_set(logical);
        let (slot, cached) = {
            let g = rlock(&self.table);
            let slot = g.slots.get(phys).and_then(Option::as_ref).cloned();
            let cached = g.listed.get(phys).filter(|l| !l.is_empty()).cloned();
            (slot, cached)
        };
        let mut w = Writer::default();
        let Some(slot) = slot else {
            w.u8(0);
            w.u32(0);
            return Ok(w.bytes);
        };
        if let Some(id) = slot.as_ref().identity() {
            w.u8(1);
            w.hash(id);
        } else {
            w.u8(0);
        }
        let entries = cached.unwrap_or_else(|| slot.as_ref().list());
        w.len_of(&entries);
        for e in &entries {
            w.str(&e.path);
        }
        Ok(w.bytes)
    }

    /// Serves `OP_SRC_READ` (`SRC_MOD_BYTES`, `SRC_MOD_BLOB_AND_BYTES`,
    /// `SRC_SET_PATH`, `SRC_MOD_META`).
    pub(crate) fn op_read(
        &self,
        scope: &RunScope<'a>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        match r.u8() {
            op::SRC_MOD_BYTES => {
                let m = r.u32() as usize;
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                Ok(scope
                    .texts
                    .get()
                    .and_then(|t| t.get(m).map(|s| s.as_bytes().to_vec()))
                    .unwrap_or_default())
            }
            op::SRC_MOD_BLOB_AND_BYTES => {
                let m = r.u32() as usize;
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                let Some(texts) = scope.texts.get() else {
                    return Ok(vec![0; 4]);
                };
                let Some(text) = texts.get(m) else {
                    return Ok(vec![0; 4]);
                };
                let id = scope
                    .text_blobs
                    .get()
                    .and_then(|slots| slots.get(m))
                    .map_or_else(
                        || scope.push_text_blob(Arc::clone(text)),
                        |slot| *slot.get_or_init(|| scope.push_text_blob(Arc::clone(text))),
                    );
                let bytes = text.as_bytes();
                let mut out = Vec::with_capacity(4 + bytes.len());
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(bytes);
                Ok(out)
            }
            op::SRC_SET_PATH => {
                let (logical, path) = (r.u32() as usize, r.str());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                let phys = scope.resolve_set(logical);
                let slot = rlock(&self.table)
                    .slots
                    .get(phys)
                    .and_then(Option::as_ref)
                    .cloned();
                Ok(slot
                    .and_then(|s| s.as_ref().read(path))
                    .map_or_default(|b| b.to_vec()))
            }
            op::SRC_MOD_META => {
                let mods: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                let Some(texts) = scope.texts.get() else {
                    return Ok(vec![0; 4]);
                };
                let g = rlock(&self.table);
                let mut w = Writer::default();
                w.len_of(&mods);
                for m in mods {
                    let meta = texts.source_of(m).and_then(|(pkg, path)| {
                        g.slots
                            .get(usize::from(pkg))?
                            .as_ref()?
                            .as_ref()
                            .precomputed_skim(path)
                    });
                    if let Some(bytes) = meta {
                        w.u8(1);
                        w.blob(bytes);
                    } else {
                        w.u8(0);
                    }
                }
                Ok(w.bytes)
            }
            other => Err(format!("an unknown OP_SRC_READ mode {other}")),
        }
    }
}

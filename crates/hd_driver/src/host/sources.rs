//! Domain-agnostic source-set access (`OP_SRC_*`) and process-wide std index
//! cache (`OP_STD_INDEX_*`) for [`super::DriverHost`].
//!
//! All source sets (package sets followed by auxiliary sets such as host
//! declaration trees) are addressed uniformly by `set_id: u32`. Module texts are
//! read lazily through [`Texts`] and cached at most once per module as a `BlobId`.

use std::sync::OnceLock;

use hd_base::wire::{Reader, Writer};
use hd_project::{SourceEntry, SourceSet};

use super::blobs::BlobArena;
use super::op;
use crate::{StandardLibrary, Texts};

/// Per-run source sets, lazy module texts, and cached text `BlobId`s.
pub(crate) struct SourceState<'a> {
    sets: Vec<&'a dyn SourceSet>,
    listed: Vec<Vec<SourceEntry>>,
    pub(crate) texts: OnceLock<Texts<'a>>,
    text_blobs: OnceLock<Vec<OnceLock<u32>>>,
}

impl<'a> SourceState<'a> {
    pub(crate) fn new(sets: Vec<&'a dyn SourceSet>, listed: Vec<Vec<SourceEntry>>) -> Self {
        Self {
            sets,
            listed,
            texts: OnceLock::new(),
            text_blobs: OnceLock::new(),
        }
    }

    pub(crate) fn from_texts(texts: Texts<'a>) -> Self {
        let n = texts.len();
        let s = Self::new(Vec::new(), Vec::new());
        let _ = s.texts.set(texts);
        let _ = s.text_blobs.set((0..n).map(|_| OnceLock::new()).collect());
        s
    }

    pub(crate) fn changed(&self) -> Option<&str> {
        self.texts.get().and_then(Texts::changed)
    }

    /// Serves `OP_SRC_BIND` (coordinator-only): binds module indices `0..n` to
    /// `(set_id, entry_idx)` pairs in `self.listed`.
    pub(crate) fn op_bind(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let sources: Vec<(u16, String)> = (0..r.count())
            .filter_map(|_| {
                let (p, at) = (r.u32() as usize, r.u32() as usize);
                Some((
                    u16::try_from(p).ok()?,
                    self.listed.get(p)?.get(at)?.path.clone(),
                ))
            })
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_BIND request".to_owned());
        }
        let n = sources.len();
        let _ = self.texts.set(Texts::lazy(&sources, &self.sets));
        let _ = self
            .text_blobs
            .set((0..n).map(|_| OnceLock::new()).collect());
        Ok(Vec::new())
    }

    /// Serves `OP_SRC_LIST`: `[has_id: u8, (id: hash)?, count: u32, path*]`.
    pub(crate) fn op_list(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let set_id = r.u32() as usize;
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_LIST request".to_owned());
        }
        let mut w = Writer::default();
        let Some(&set) = self.sets.get(set_id) else {
            w.u8(0);
            w.u32(0);
            return Ok(w.bytes);
        };
        if let Some(id) = set.identity() {
            w.u8(1);
            w.hash(id);
        } else {
            w.u8(0);
        }
        let fresh;
        let entries = if let Some(l) = self.listed.get(set_id) {
            l.as_slice()
        } else {
            fresh = set.list();
            &fresh
        };
        w.len_of(entries);
        for e in entries {
            w.str(&e.path);
        }
        Ok(w.bytes)
    }

    /// Serves `OP_SRC_READ` (`SRC_MOD_BYTES`, `SRC_MOD_BLOB_AND_BYTES`, `SRC_SET_PATH`).
    pub(crate) fn op_read(&self, blobs: &BlobArena, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        match r.u8() {
            op::SRC_MOD_BYTES => {
                let m = r.u32() as usize;
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                Ok(self
                    .texts
                    .get()
                    .and_then(|t| (m < t.len()).then(|| t[m].as_bytes().to_vec()))
                    .unwrap_or_default())
            }
            op::SRC_MOD_BLOB_AND_BYTES => {
                let m = r.u32() as usize;
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                let Some((texts, tblobs)) = self.texts.get().zip(self.text_blobs.get()) else {
                    return Ok(vec![0; 4]);
                };
                if m >= texts.len() {
                    return Ok(vec![0; 4]);
                }
                let bytes = texts[m].as_bytes();
                let id = *tblobs[m].get_or_init(|| blobs.push_bytes(bytes));
                let mut out = Vec::with_capacity(4 + bytes.len());
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(bytes);
                Ok(out)
            }
            op::SRC_SET_PATH => {
                let (set_id, path) = (r.u32() as usize, r.str());
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                Ok(self
                    .sets
                    .get(set_id)
                    .and_then(|s| s.read(path))
                    .map_or_default(|b| b.to_vec()))
            }
            other => Err(format!("an unknown OP_SRC_READ mode {other}")),
        }
    }

    /// Serves `OP_SRC_SKIM` (coordinator-only): batch precomputed skim lookup.
    pub(crate) fn op_skim(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let mods: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_SKIM request".to_owned());
        }
        let Some(texts) = self.texts.get() else {
            return Ok(vec![0; 4]);
        };
        let mut w = Writer::default();
        w.len_of(&mods);
        for m in mods {
            let skim = texts
                .source_of(m)
                .and_then(|(pkg, path)| self.sets.get(usize::from(pkg))?.precomputed_skim(path));
            if let Some(bytes) = skim {
                w.u8(1);
                w.blob(bytes);
            } else {
                w.u8(0);
            }
        }
        Ok(w.bytes)
    }
}

/// Serves `OP_STD_INDEX_GET`: `[std_hash: Hash128, bytes...]`.
pub(crate) fn op_std_index_get(
    std: &StandardLibrary,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    if !r.at_end() {
        return Err("a malformed OP_STD_INDEX_GET request".to_owned());
    }
    let held = std.held_import_index().unwrap_or(&[]);
    let mut w = Writer {
        bytes: Vec::with_capacity(16 + held.len()),
    };
    w.hash(std.hash);
    w.bytes.extend_from_slice(held);
    Ok(w.bytes)
}

/// Serves `OP_STD_INDEX_PUT`: stores `bytes` in the process-wide std index.
pub(crate) fn op_std_index_put(
    std: &StandardLibrary,
    r: &mut Reader<'_>,
) -> Result<Vec<u8>, String> {
    let bytes = r.blob();
    if !r.ok() || !r.at_end() {
        return Err("a malformed OP_STD_INDEX_PUT request".to_owned());
    }
    std.keep_import_index(bytes.into());
    Ok(Vec::new())
}

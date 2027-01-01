//! Domain-agnostic source-set access (`OP_SRC_*`) for [`super::DriverHost`].
//!
//! All source sets (package sets followed by auxiliary sets) are addressed
//! uniformly by `set_id: u32`. Module texts are read lazily through [`Texts`]
//! and shared zero-copy into [`BlobArena`] via `Blob::Text(Arc<str>)`, with
//! the per-module `BlobId` slot table kept once per run on [`super::RunState`].

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_project::{SourceEntry, SourceSet, content_stamp};

use super::blobs::BlobArena;
use super::op;
use crate::Texts;
use crate::texts::TextOrigin;

/// In-memory file set, optionally overlaying a parent run's source set.
struct MemSet<'a> {
    base: TextOrigin<'a>,
    base_listed: Vec<SourceEntry>,
    files: BTreeMap<String, (Arc<[u8]>, Hash128)>,
}

impl SourceSet for MemSet<'_> {
    fn list(&self) -> Vec<SourceEntry> {
        let mut map: BTreeMap<String, Hash128> = self
            .base_listed
            .iter()
            .map(|e| (e.path.clone(), e.stamp))
            .collect();
        map.extend(self.files.iter().map(|(p, (_, s))| (p.clone(), *s)));
        map.into_iter()
            .map(|(path, stamp)| SourceEntry { path, stamp })
            .collect()
    }

    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.files
            .get(path)
            .map(|(b, _)| Arc::clone(b))
            .or_else(|| self.base.as_set()?.read(path))
    }

    fn identity(&self) -> Option<Hash128> {
        None
    }

    fn partial(&self) -> bool {
        self.base.as_set().is_some_and(SourceSet::partial)
    }

    fn has_read_errors(&self) -> bool {
        self.base.as_set().is_some_and(SourceSet::has_read_errors)
    }

    fn read_error(&self) -> Option<String> {
        self.base.as_set()?.read_error()
    }

    fn precomputed_skim(&self, path: &str) -> Option<&[u8]> {
        (!self.files.contains_key(path))
            .then(|| self.base.as_set()?.precomputed_skim(path))
            .flatten()
    }

    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        let base = match &self.base {
            TextOrigin::Gone => TextOrigin::Gone,
            other => TextOrigin::Detached(other.as_set()?.detach()?),
        };
        Some(Arc::new(MemSet {
            base,
            base_listed: self.base_listed.clone(),
            files: self.files.clone(),
        }))
    }
}

/// Per-run source sets and lazy module texts.
pub(crate) struct SourceState<'a> {
    sets: Vec<TextOrigin<'a>>,
    listed: Vec<Vec<SourceEntry>>,
    pub(crate) texts: OnceLock<Texts<'a>>,
}

impl<'a> SourceState<'a> {
    pub(crate) fn new(sets: Vec<&'a dyn SourceSet>, listed: Vec<Vec<SourceEntry>>) -> Self {
        Self {
            sets: sets.into_iter().map(TextOrigin::Set).collect(),
            listed,
            texts: OnceLock::new(),
        }
    }

    fn get_set(&self, id: usize) -> Result<(TextOrigin<'a>, Vec<SourceEntry>), String> {
        let origin = self
            .sets
            .get(id)
            .cloned()
            .ok_or_else(|| format!("an unknown source set id {id}"))?;
        let entries = self
            .listed
            .get(id)
            .cloned()
            .unwrap_or_else(|| origin.as_set().map_or_default(SourceSet::list));
        Ok((origin, entries))
    }

    /// Builds a child run's `SourceState` from the `sets` array of `OP_RUN_BEGIN`.
    pub(crate) fn child_for_run(&self, r: &mut Reader<'_>) -> Result<Self, String> {
        let count = r.count();
        let (mut sets, mut listed) = (Vec::with_capacity(count), Vec::with_capacity(count));
        for _ in 0..count {
            match r.u8() {
                op::RUN_SET_PARENT => {
                    let (origin, entries) = self.get_set(r.u32() as usize)?;
                    sets.push(origin);
                    listed.push(entries);
                }
                op::RUN_SET_MEM => {
                    let (base, base_listed) = match r.u8() {
                        0 => (TextOrigin::Gone, Vec::new()),
                        1 => self.get_set(r.u32() as usize)?,
                        other => return Err(format!("an unknown RUN_SET_MEM base flag {other}")),
                    };
                    let mut files = BTreeMap::new();
                    for _ in 0..r.count() {
                        let (path, bytes) = (r.str().to_owned(), r.blob());
                        files.insert(path, (Arc::from(bytes), content_stamp(bytes)));
                    }
                    let set: Arc<dyn SourceSet + Send + Sync + 'a> = Arc::new(MemSet {
                        base,
                        base_listed,
                        files,
                    });
                    listed.push(set.list());
                    sets.push(TextOrigin::Owned(set));
                }
                other => return Err(format!("an unknown OP_RUN_BEGIN set kind {other}")),
            }
        }
        Ok(Self {
            sets,
            listed,
            texts: OnceLock::new(),
        })
    }

    pub(crate) fn changed(&self) -> Option<&str> {
        self.texts.get().and_then(Texts::changed)
    }

    /// Serves `OP_SRC_BIND` (coordinator-only): binds module indices `0..n` to
    /// `(set_id, entry_idx)` pairs in `self.listed` and initializes `text_blobs`
    /// once on `HostKeep`.
    pub(crate) fn op_bind(
        &self,
        text_blobs: &OnceLock<Box<[OnceLock<u32>]>>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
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
        let _ = self
            .texts
            .set(Texts::lazy_origins(&sources, self.sets.clone()));
        let _ = text_blobs.set((0..n).map(|_| OnceLock::new()).collect());
        Ok(Vec::new())
    }

    /// Serves `OP_SRC_LIST`: `[has_id: u8, (id: hash)?, count: u32, path*]`.
    pub(crate) fn op_list(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let set_id = r.u32() as usize;
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_SRC_LIST request".to_owned());
        }
        let mut w = Writer::default();
        let Some(set) = self.sets.get(set_id).and_then(TextOrigin::as_set) else {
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

    /// Serves `OP_SRC_READ` (`SRC_MOD_BYTES`, `SRC_MOD_BLOB_AND_BYTES`,
    /// `SRC_SET_PATH`, `SRC_MOD_META`).
    pub(crate) fn op_read(
        &self,
        blobs: &BlobArena,
        text_blobs: &OnceLock<Box<[OnceLock<u32>]>>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        match r.u8() {
            op::SRC_MOD_BYTES => {
                let m = r.u32() as usize;
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                Ok(self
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
                let Some(texts) = self.texts.get() else {
                    return Ok(vec![0; 4]);
                };
                let Some(text) = texts.get(m) else {
                    return Ok(vec![0; 4]);
                };
                let id = text_blobs.get().and_then(|slots| slots.get(m)).map_or_else(
                    || blobs.push_text(Arc::clone(text)),
                    |slot| *slot.get_or_init(|| blobs.push_text(Arc::clone(text))),
                );
                let bytes = text.as_bytes();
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
                    .and_then(TextOrigin::as_set)
                    .and_then(|s| s.read(path))
                    .map_or_default(|b| b.to_vec()))
            }
            op::SRC_MOD_META => {
                let mods: Vec<usize> = (0..r.count()).map(|_| r.u32() as usize).collect();
                if !r.ok() || !r.at_end() {
                    return Err("a malformed OP_SRC_READ request".to_owned());
                }
                let Some(texts) = self.texts.get() else {
                    return Ok(vec![0; 4]);
                };
                let mut w = Writer::default();
                w.len_of(&mods);
                for m in mods {
                    let meta = texts.source_of(m).and_then(|(pkg, path)| {
                        self.sets
                            .get(usize::from(pkg))?
                            .as_set()?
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

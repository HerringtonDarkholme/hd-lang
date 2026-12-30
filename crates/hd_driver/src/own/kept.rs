//! The owned bodies of a run, held in an opaque byte arena (`Blobs`) so warm
//! cache hits never copy body bytes across the Wasm stage boundary, and decoded
//! lazily on first Rust read (`Run::kept_body`).

use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock};

use crate::tir::{Body, BodyKind, u32_of};
use hd_base::{DefId, Hash128};

use super::super::{CacheSection, ProgramTables, Run, lock};

/// Zero-copy slice of a body wire blob (either mmap/cache-backed or freshly
/// emitted bytes).
#[derive(Clone)]
pub(crate) enum Blob {
    Stored(CacheSection),
    Made(Arc<[u8]>),
}

impl Deref for Blob {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Blob::Stored(section) => section,
            Blob::Made(bytes) => bytes,
        }
    }
}

/// Append-only arena of body wire blobs indexed by `u32` `BlobId`.
///
/// Cost: O(1) amortized push and lookup under one uncontended lock; zero bytes
/// copied on `get` (only an `Arc` clone).
#[derive(Default)]
pub(crate) struct Blobs {
    all: Mutex<Vec<Blob>>,
}

impl Blobs {
    pub(crate) fn put_stored(&self, section: CacheSection) -> u32 {
        let mut all = lock(&self.all);
        let id = u32_of(all.len());
        all.push(Blob::Stored(section));
        id
    }

    pub(crate) fn put_made(&self, wire: Arc<[u8]>) -> u32 {
        let mut all = lock(&self.all);
        let id = u32_of(all.len());
        all.push(Blob::Made(wire));
        id
    }

    pub(crate) fn get(&self, id: u32) -> Option<Blob> {
        lock(&self.all).get(id as usize).cloned()
    }
}

/// What the bytes of an owned form say to the key of its unit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Named {
    /// Their hash (`crate::tir::body::tir_hash`).
    pub(crate) hash: Hash128,
    /// The declarations that they name, with their ancestors.
    pub(crate) paths: Box<[Hash128]>,
}

impl Named {
    /// Of the bytes `wire`; `None` when their tables do not read.
    pub(crate) fn of(wire: &[u8]) -> Option<Self> {
        Some(Self {
            hash: crate::tir::body::tir_hash(wire),
            paths: crate::tir::body::path_hashes(wire)?.into(),
        })
    }
}

/// An owned body that the run keeps: referenced by `BlobId` in [`Blobs`] (or
/// decoded inline for a body collection generated itself) and decoded on first
/// Rust read.
pub(crate) struct KeptBody {
    pub(crate) item: DefId,
    /// Index in `Run::blobs`, or `None` for a body constructed inline.
    blob: Option<u32>,
    /// `None` inside for bytes that do not read.
    body: OnceLock<Option<Body>>,
    /// Lazily computed hash and declared paths of the wire bytes.
    named: OnceLock<Option<Named>>,
    pub(crate) kind: BodyKind,
    /// How many instructions it has.
    pub(crate) len: usize,
}

impl From<Body> for KeptBody {
    fn from(body: Body) -> Self {
        Self {
            item: body.item,
            blob: None,
            kind: body.kind,
            len: body.len(),
            body: OnceLock::from(Some(body)),
            named: OnceLock::new(),
        }
    }
}

impl KeptBody {
    pub(crate) fn from_blob(item: DefId, blob: u32, kind: BodyKind, len: usize) -> Self {
        Self {
            item,
            blob: Some(blob),
            body: OnceLock::new(),
            named: OnceLock::new(),
            kind,
            len,
        }
    }

    /// The hash of everything it holds but its syntax nodes
    /// (`crate::tir::body::tir_hash`), and every declaration it names, with its
    /// ancestors. Computed once per body from its arena blob or decoded bytes.
    pub(crate) fn as_named(&self, blobs: &Blobs) -> Option<&Named> {
        self.named
            .get_or_init(|| {
                if let Some(id) = self.blob {
                    return Named::of(&blobs.get(id)?);
                }
                Named::of(self.body.get()?.as_ref()?.bytes())
            })
            .as_ref()
    }
}

impl Run<'_> {
    /// The body of `kept`, whose bytes are read on the first ask.
    pub(crate) fn kept_body<'b>(&self, p: &ProgramTables, kept: &'b KeptBody) -> Option<&'b Body> {
        let read = || {
            let blob = self.blobs.get(kept.blob?)?;
            let Some(body) = Body::of(kept.item, &blob) else {
                lock(&p.bodies.own_error)
                    .get_or_insert_with(|| "a stored owned body does not read".to_owned());
                return None;
            };
            let path = self.paths.path(body.item);
            lock(&self.counters).owned_decoded.push(path);
            Some(body)
        };
        kept.body.get_or_init(read).as_ref()
    }
}

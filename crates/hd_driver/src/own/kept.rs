//! The owned bodies of a run, held in an opaque zero-copy byte arena (`Blobs`)
//! so warm cache hits and link emitter requests never copy body bytes across
//! the Wasm stage boundary.

use std::ops::Deref;
use std::sync::{Arc, Mutex};

use crate::tir::u32_of;

use super::super::{CacheSection, lock};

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

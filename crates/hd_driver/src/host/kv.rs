//! Generic namespace-keyed shared board (`KvBoard`) and RAII condvar
//! deduplication (`ClaimGuard`) for [`super::DriverHost`].
//!
//! Dense `Vec` storage for small `u32` keys (`< DENSE_LIMIT`) with a `BTreeMap`
//! fallback for sparse keys gives O(1) zero-hash lookup; byte-stream append logs
//! avoid per-item heap allocation; per-`(ns, key)` condvar claims store
//! refcounted [`ClaimPart`]s read atomically under the slot lock so `OP_CLAIM`
//! hits never race with `OP_CLAIM_EVICT` and worker traps/panics reset
//! `Running` to `Idle`.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};

use hd_base::wire::{Reader, Writer};

use super::blobs::{Blob, BlobArena};
use super::{op, rlock, wlock};
use crate::lock;

const DENSE_LIMIT: usize = 65_536;

struct Keyed<T> {
    dense: Vec<Option<T>>,
    sparse: BTreeMap<u32, T>,
}

impl<T> Default for Keyed<T> {
    fn default() -> Self {
        Self {
            dense: Vec::new(),
            sparse: BTreeMap::new(),
        }
    }
}

impl<T> Keyed<T> {
    fn get(&self, key: u32) -> Option<&T> {
        let idx = key as usize;
        if idx < DENSE_LIMIT {
            self.dense.get(idx).and_then(Option::as_ref)
        } else {
            self.sparse.get(&key)
        }
    }

    fn set(&mut self, key: u32, val: T) {
        let idx = key as usize;
        if idx < DENSE_LIMIT {
            if self.dense.len() <= idx {
                self.dense.resize_with(idx + 1, || None);
            }
            self.dense[idx] = Some(val);
        } else {
            self.sparse.insert(key, val);
        }
    }

    fn get_or_default(&mut self, key: u32) -> &T
    where
        T: Default,
    {
        let idx = key as usize;
        if idx < DENSE_LIMIT {
            if self.dense.len() <= idx {
                self.dense.resize_with(idx + 1, || None);
            }
            self.dense[idx].get_or_insert_with(T::default)
        } else {
            self.sparse.entry(key).or_default()
        }
    }
}

/// One refcounted piece stored inside a completed `OP_CLAIM` slot.
#[derive(Clone)]
enum ClaimPart {
    Raw(Arc<[u8]>),
    LenBlob(Blob),
}

#[derive(Default)]
enum ClaimState {
    #[default]
    Idle,
    Running,
    Done(Arc<[ClaimPart]>),
}

#[derive(Default)]
struct ClaimSlot {
    state: Mutex<ClaimState>,
    done: Condvar,
}

/// RAII guard for an active `OP_CLAIM` owned by a job. If dropped without
/// `finish`, resets the slot to `Idle` and wakes waiting threads.
pub(crate) struct ClaimGuard {
    ns: u8,
    key: u32,
    slot: Arc<ClaimSlot>,
    finished: bool,
}

impl ClaimGuard {
    fn finish(mut self, parts: Arc<[ClaimPart]>) {
        self.finished = true;
        *lock(&self.slot.state) = ClaimState::Done(parts);
        self.slot.done.notify_all();
    }
}

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if !self.finished {
            let mut s = lock(&self.slot.state);
            if matches!(*s, ClaimState::Running) {
                *s = ClaimState::Idle;
                self.slot.done.notify_all();
            }
        }
    }
}

/// Shared namespace-keyed board, append logs, and condvar claim table.
#[derive(Default)]
pub(crate) struct KvBoard {
    maps: RwLock<Vec<Keyed<Box<[u8]>>>>,
    logs: Mutex<Vec<Vec<u8>>>,
    claims: RwLock<Vec<Keyed<Arc<ClaimSlot>>>>,
}

impl KvBoard {
    /// Serves `OP_KV_GET`: `[ns: u8, key: u32]` -> `[1, bytes...]` or `[]`.
    pub(crate) fn op_get(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (ns, key) = (r.u8() as usize, r.u32());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_KV_GET request".to_owned());
        }
        let g = rlock(&self.maps);
        let Some(val) = g.get(ns).and_then(|m| m.get(key)) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(1 + val.len());
        out.push(1);
        out.extend_from_slice(val);
        Ok(out)
    }

    /// Serves `OP_KV_PUT`: batched `[count: u32, (ns: u8, key: u32, val: blob)*]`.
    pub(crate) fn op_put(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let items: Vec<(usize, u32, &[u8])> = (0..r.count())
            .map(|_| (r.u8() as usize, r.u32(), r.blob()))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_KV_PUT request".to_owned());
        }
        if let Some(max_ns) = items.iter().map(|&(ns, _, _)| ns).max() {
            let mut g = wlock(&self.maps);
            if g.len() <= max_ns {
                g.resize_with(max_ns + 1, Keyed::default);
            }
            for (ns, key, val) in items {
                g[ns].set(key, Box::from(val));
            }
        }
        Ok(Vec::new())
    }

    /// Serves `OP_KV_APPEND`: batched `[count: u32, (ns: u8, bytes: blob)*]`.
    pub(crate) fn op_append(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let items: Vec<(usize, &[u8])> = (0..r.count())
            .map(|_| (r.u8() as usize, r.blob()))
            .collect();
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_KV_APPEND request".to_owned());
        }
        if let Some(max_ns) = items.iter().map(|&(ns, _)| ns).max() {
            let mut g = lock(&self.logs);
            if g.len() <= max_ns {
                g.resize_with(max_ns + 1, Vec::new);
            }
            for (ns, bytes) in items {
                g[ns].extend_from_slice(bytes);
            }
        }
        Ok(Vec::new())
    }

    /// Serves `OP_KV_TAIL`: `[ns: u8, byte_offset: u32]` -> raw bytes from offset.
    pub(crate) fn op_tail(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (ns, from) = (r.u8() as usize, r.u32() as usize);
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_KV_TAIL request".to_owned());
        }
        Ok(lock(&self.logs)
            .get(ns)
            .map_or_else(Vec::new, |log| log[from.min(log.len())..].to_vec()))
    }

    fn claim_slot(&self, ns: u8, key: u32) -> Arc<ClaimSlot> {
        let ns_idx = usize::from(ns);
        if let Some(slot) = rlock(&self.claims).get(ns_idx).and_then(|t| t.get(key)) {
            return Arc::clone(slot);
        }
        let mut g = wlock(&self.claims);
        if g.len() <= ns_idx {
            g.resize_with(ns_idx + 1, Keyed::default);
        }
        Arc::clone(g[ns_idx].get_or_default(key))
    }

    /// Serves `OP_CLAIM`: deduplicates concurrent work on `(ns, key)`.
    /// On hit, clones the slot's refcounted [`ClaimPart`]s atomically under the
    /// slot lock so a concurrent `OP_CLAIM_EVICT` can never race with readers.
    pub(crate) fn op_claim(
        &self,
        claims: &mut Vec<ClaimGuard>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let (ns, key) = (r.u8(), r.u32());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CLAIM request".to_owned());
        }
        if claims.iter().any(|c| c.ns == ns && c.key == key) {
            return Err(format!(
                "a re-entrant OP_CLAIM on already-held ({ns}, {key})"
            ));
        }
        let slot = self.claim_slot(ns, key);
        let mut state = slot
            .done
            .wait_while(lock(&slot.state), |s| matches!(s, ClaimState::Running))
            .unwrap_or_else(PoisonError::into_inner);
        match &*state {
            ClaimState::Done(parts) => {
                let parts = Arc::clone(parts);
                drop(state);
                let total: usize = 1 + parts
                    .iter()
                    .map(|p| match p {
                        ClaimPart::Raw(b) => b.len(),
                        ClaimPart::LenBlob(b) => 4 + b.as_bytes().len(),
                    })
                    .sum::<usize>();
                let mut w = Writer {
                    bytes: Vec::with_capacity(total),
                };
                w.u8(op::CLAIM_HIT);
                for p in &*parts {
                    match p {
                        ClaimPart::Raw(b) => w.bytes.extend_from_slice(b),
                        ClaimPart::LenBlob(b) => w.blob(b.as_bytes()),
                    }
                }
                Ok(w.bytes)
            }
            ClaimState::Idle => {
                *state = ClaimState::Running;
                drop(state);
                claims.push(ClaimGuard {
                    ns,
                    key,
                    slot,
                    finished: false,
                });
                Ok(vec![op::CLAIM_WON])
            }
            // ruled out: `wait_while` above returns, with the lock held, only once
            // the state is no longer `Running`.
            ClaimState::Running => unreachable!("wait_while exited while Running"),
        }
    }

    /// Serves `OP_CLAIM_FINISH`: commits refcounted parts (`CLAIM_PART_INLINE`
    /// or `CLAIM_PART_LEN_BLOB`) to an active `(ns, key)` claim and wakes waiters.
    pub(crate) fn op_claim_finish(
        blobs: &BlobArena,
        claims: &mut Vec<ClaimGuard>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let (ns, key, count) = (r.u8(), r.u32(), r.count());
        let mut parts = Vec::with_capacity(count);
        for _ in 0..count {
            match r.u8() {
                op::CLAIM_PART_INLINE => parts.push(ClaimPart::Raw(Arc::from(r.blob()))),
                op::CLAIM_PART_LEN_BLOB => parts.push(ClaimPart::LenBlob(blobs.get(r.u32())?)),
                other => return Err(format!("an unknown OP_CLAIM_FINISH part tag {other}")),
            }
        }
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CLAIM_FINISH request".to_owned());
        }
        let Some(pos) = claims.iter().position(|c| c.ns == ns && c.key == key) else {
            return Err(format!(
                "OP_CLAIM_FINISH without active claim ({ns}, {key})"
            ));
        };
        claims.swap_remove(pos).finish(parts.into());
        Ok(Vec::new())
    }

    /// Serves `OP_CLAIM_EVICT`: resets settled `Done` claims in `ns` to `Idle`
    /// and drops their refcounted parts outside the lock.
    pub(crate) fn op_claim_evict(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (ns, keys): (usize, Vec<u32>) =
            (r.u8() as usize, (0..r.count()).map(|_| r.u32()).collect());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CLAIM_EVICT request".to_owned());
        }
        let slots: Vec<Arc<ClaimSlot>> = {
            let g = rlock(&self.claims);
            match g.get(ns) {
                Some(t) => keys.iter().filter_map(|&k| t.get(k).cloned()).collect(),
                None => Vec::new(),
            }
        };
        let mut dropped = Vec::new();
        for s in slots {
            let mut st = lock(&s.state);
            if matches!(*st, ClaimState::Done(_)) {
                dropped.push(std::mem::replace(&mut *st, ClaimState::Idle));
            }
        }
        drop(dropped);
        Ok(Vec::new())
    }
}

//! Generic namespace-keyed shared board (`KvBoard`) and RAII condvar
//! deduplication (`ClaimGuard`) for [`super::DriverHost`].
//!
//! Dense `Vec` storage for small `u32` keys (`< DENSE_LIMIT`) with a `BTreeMap`
//! fallback for sparse keys gives O(1) zero-hash lookup; byte-stream append logs
//! avoid per-item heap allocation; per-`(ns, key)` condvar claims are protected
//! by [`ClaimGuard`] so a worker trap or panic resets `Running` to `Idle`.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};

use hd_base::wire::{Reader, Writer};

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

#[derive(Default)]
enum ClaimState {
    #[default]
    Idle,
    Running,
    Done(Arc<[u8]>),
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
    fn finish(mut self, val: Arc<[u8]>) {
        self.finished = true;
        *lock(&self.slot.state) = ClaimState::Done(val);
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
            ClaimState::Done(val) => {
                let mut out = Vec::with_capacity(1 + val.len());
                out.push(op::CLAIM_HIT);
                out.extend_from_slice(val);
                Ok(out)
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
            ClaimState::Running => unreachable!("wait_while exited while Running"),
        }
    }

    /// Serves `OP_CLAIM_FINISH`: commits `val` to an active `(ns, key)` claim.
    pub(crate) fn op_claim_finish(
        claims: &mut Vec<ClaimGuard>,
        r: &mut Reader<'_>,
    ) -> Result<Vec<u8>, String> {
        let (ns, key, val) = (r.u8(), r.u32(), r.blob());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CLAIM_FINISH request".to_owned());
        }
        let Some(pos) = claims.iter().position(|c| c.ns == ns && c.key == key) else {
            return Err(format!(
                "OP_CLAIM_FINISH without active claim ({ns}, {key})"
            ));
        };
        claims.swap_remove(pos).finish(Arc::from(val));
        Ok(Vec::new())
    }

    /// Serves `OP_CLAIM_EVICT`: resets settled `Done` claims in `ns` to `Idle`
    /// and returns their previous values so callers can free referenced blobs.
    pub(crate) fn op_claim_evict(&self, r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
        let (ns, keys): (usize, Vec<u32>) =
            (r.u8() as usize, (0..r.count()).map(|_| r.u32()).collect());
        if !r.ok() || !r.at_end() {
            return Err("a malformed OP_CLAIM_EVICT request".to_owned());
        }
        let slots: Vec<Option<Arc<ClaimSlot>>> = {
            let g = rlock(&self.claims);
            match g.get(ns) {
                Some(t) => keys.iter().map(|&k| t.get(k).cloned()).collect(),
                None => vec![None; keys.len()],
            }
        };
        let mut w = Writer::default();
        w.len_of(&slots);
        for slot in slots {
            let evicted = slot.and_then(|s| {
                let mut st = lock(&s.state);
                matches!(*st, ClaimState::Done(_))
                    .then(|| match std::mem::replace(&mut *st, ClaimState::Idle) {
                        ClaimState::Done(val) => Some(val),
                        _ => None,
                    })
                    .flatten()
            });
            if let Some(val) = evicted {
                w.u8(1);
                w.blob(&val);
            } else {
                w.u8(0);
            }
        }
        Ok(w.bytes)
    }
}

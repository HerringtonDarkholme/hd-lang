//! The places that the last run of a command recorded, which any thread
//! searches and reads from without the stage. The stage gives the record
//! ([`Job::Places`]) and opens the packs, and is told at the end which rows
//! were used.

use std::cmp::Ordering;
use std::fs::File;
use std::sync::atomic::{self, AtomicU8};
use std::sync::{Arc, PoisonError, RwLock};

use hd_base::{Hash128, HashMap};

use super::{Entry, Job, Store, machine};

/// The bytes before the first row, and those of a row: a kind, a key, a pack,
/// an offset, a length and a time (`selfhost/src/cache/format.hd`).
const HEADER: usize = 32;
const ROW: usize = 58;

/// An open pack and its length, or None for one that is gone.
type Pack = Option<(Arc<File>, u64)>;

pub(super) struct Places {
    /// The record as its file holds it, sorted by kind and key.
    record: Vec<u8>,
    count: usize,
    /// A bit for each row that was used.
    used: Vec<AtomicU8>,
    packs: RwLock<HashMap<Hash128, Pack>>,
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    // ruled out: every caller stays in a row.
    bytes[at..at + N].try_into().expect("bytes of a row")
}

fn hash(row: &[u8], at: usize) -> Hash128 {
    Hash128(u128::from_le_bytes(number(row, at)))
}

impl Places {
    pub(super) fn new(record: Vec<u8>) -> Places {
        let count = record.len().saturating_sub(HEADER) / ROW;
        Places {
            used: (0..count.div_ceil(8)).map(|_| AtomicU8::new(0)).collect(),
            packs: RwLock::default(),
            record,
            count,
        }
    }

    fn row(&self, i: usize) -> &[u8] {
        &self.record[HEADER + i * ROW..][..ROW]
    }

    /// The row of `entry`. cost: O(log(rows)).
    fn find(&self, (kind, key): Entry) -> Option<usize> {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = usize::midpoint(low, high);
            let row = self.row(middle);
            let there = (u16::from_le_bytes(number(row, 0)), hash(row, 2));
            match there.cmp(&(kind as u16, key)) {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Some(middle),
            }
        }
        None
    }

    /// The bytes of `entry` where the last run found them. None when the
    /// index has to say. cost: one read; the first of a pack asks the stage.
    pub(super) fn read(&self, store: &Store, entry: Entry) -> Option<Arc<[u8]>> {
        let at = self.find(entry)?;
        let row = self.row(at);
        let (offset, len) = (
            u64::from_le_bytes(number(row, 34)),
            u64::from_le_bytes(number(row, 42)),
        );
        let (file, size) = self.pack(store, hash(row, 18))?;
        // A run may still append to its pack: then the stage looks again.
        if offset.checked_add(len)? > size {
            return None;
        }
        let bytes = machine::read_exact_at(&file, usize::try_from(len).ok()?, offset).ok()?;
        self.used[at / 8].fetch_or(1 << (at % 8), atomic::Ordering::Relaxed);
        Some(bytes)
    }

    fn pack(&self, store: &Store, id: Hash128) -> Pack {
        let packs = self.packs.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(pack) = packs.get(&id) {
            return pack.clone();
        }
        drop(packs);
        let pack = store.job(Job::Pack, &id.0.to_le_bytes(), |r, machine| {
            (r.u8() == 1)
                .then(|| Some((machine.file(r.u64())?, r.u64())))
                .flatten()
        })?;
        let mut packs = self.packs.write().unwrap_or_else(PoisonError::into_inner);
        // As many as the stage may have open, and as it does, one more closes
        // others.
        if packs.len() >= store.settings.files {
            packs.clear();
        }
        packs.insert(id, pack.clone());
        pack
    }

    /// Closes the packs, and gives the bits of the rows that were used.
    pub(super) fn end(&self) -> Vec<u8> {
        let mut packs = self.packs.write().unwrap_or_else(PoisonError::into_inner);
        packs.clear();
        let bits = self.used.iter();
        bits.map(|b| b.load(atomic::Ordering::Relaxed)).collect()
    }
}

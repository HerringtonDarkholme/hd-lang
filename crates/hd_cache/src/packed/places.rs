//! The places that the last run of a command recorded, which any thread
//! searches and reads from without the stage. The stage gives the verified
//! record ([`super::Job::Places`]), [`super::packs::PackPool`] reads the packs
//! concurrently without the stage, and the stage is told at the end which rows
//! were used ([`super::Job::Saw`]).

use std::cmp::Ordering;
use std::sync::Arc;
use std::sync::atomic::{self, AtomicU8};

use hd_base::Hash128;

use super::packs::PackRead;
use super::{Entry, Store};
use crate::EntryKind;
use crate::parts::Whole;

/// The bytes before the first row, and those of a row: a kind, a key, a pack,
/// an offset, a length and a time (`selfhost/src/cache/format.hd`).
const HEADER: usize = 32;
const ROW: usize = 58;

/// The most bytes that one read of several parts has, which the processor's
/// cache holds while they are copied.
const RUN: u64 = 256 << 10;

pub(super) struct Places {
    /// The record as its file holds it, sorted by kind and key.
    record: Vec<u8>,
    count: usize,
    /// A bit for each row that was used.
    used: Vec<AtomicU8>,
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
            record,
            count,
        }
    }

    pub(super) const fn has_rows(&self) -> bool {
        self.count > 0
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
    /// index has to say. cost: O(log(rows)) binary search + one pooled pack
    /// read.
    pub(super) fn read(&self, store: &Store, entry: Entry) -> Option<Arc<[u8]>> {
        let at = self.find(entry)?;
        let (pack, offset, len) = self.place(at);
        let PackRead::Hit(bytes) = store.packs.read(pack, offset, len) else {
            return None;
        };
        self.mark(at);
        Some(bytes)
    }

    /// The pack, the offset and the length in row `at`.
    fn place(&self, at: usize) -> (Hash128, u64, u64) {
        let row = self.row(at);
        let (offset, len) = (number(row, 34), number(row, 42));
        (
            hash(row, 18),
            u64::from_le_bytes(offset),
            u64::from_le_bytes(len),
        )
    }

    /// Adds the parts `keys` to `whole` from where the last run found them.
    /// None when one is not there. cost: O(log(rows)) for each, and a read for
    /// those that follow each other in a pack, of [`RUN`] bytes or one part.
    pub(super) fn read_parts(
        &self,
        store: &Store,
        keys: &[Hash128],
        whole: &mut Whole,
    ) -> Option<()> {
        let rows = keys.iter().map(|&key| self.find((EntryKind::Link, key)));
        let rows: Vec<usize> = rows.collect::<Option<_>>()?;
        let mut left = keys.iter().zip(&rows).peekable();
        let (mut run, mut bytes) = (Vec::new(), Vec::new());
        while let Some((&key, &at)) = left.next() {
            let (pack, offset, mut len) = self.place(at);
            run.clear();
            run.push((key, at, usize::try_from(len).ok()?));
            while let Some((&key, &at)) = left.next_if(|&(_, &at)| {
                let (next, start, more) = self.place(at);
                next == pack && offset.checked_add(len) == Some(start) && len + more <= RUN
            }) {
                let more = self.place(at).2;
                len += more;
                run.push((key, at, usize::try_from(more).ok()?));
            }
            bytes.resize(usize::try_from(len).ok()?, 0);
            store.packs.fill(pack, offset, &mut bytes)?;
            let mut rest = &bytes[..];
            for &(key, at, len) in &run {
                let (part, after) = rest.split_at_checked(len)?;
                whole.add(key, part)?;
                self.mark(at);
                rest = after;
            }
        }
        Some(())
    }

    fn mark(&self, at: usize) {
        let mask = 1 << (at % 8);
        let slot = &self.used[at / 8];
        if slot.load(atomic::Ordering::Relaxed) & mask == 0 {
            slot.fetch_or(mask, atomic::Ordering::Relaxed);
        }
    }

    /// Whether the last run had `entry` and its pack is there, without a read
    /// of it. It counts as used. cost: O(log(rows)).
    pub(super) fn has(&self, store: &Store, entry: Entry) -> bool {
        let Some(at) = self.find(entry) else {
            return false;
        };
        let there = store.packs.has(hash(self.row(at), 18));
        if there {
            self.mark(at);
        }
        there
    }

    /// Gives the bits of the rows that were used.
    pub(super) fn end(&self) -> Vec<u8> {
        let bits = self.used.iter();
        bits.map(|b| b.load(atomic::Ordering::Relaxed)).collect()
    }
}

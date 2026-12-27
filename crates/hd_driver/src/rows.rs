//! The bytes of the rows that source sets keep of their last runs
//! (`selfhost/src/graph/rows.hd`, which decides what a set keeps): two
//! records per package, one of its modules' checks and one of its units'
//! interfaces and headers.
//!
//! A record is the index that the loop of a run writes and reads
//! (`selfhost/src/graph/run.hd`), then the bytes of the rows, which the index
//! gives the places of. What a run takes borrows the record's allocation.
//!
//! Cost: one read of a record that the loop asks for, and one write of a
//! changed one.

use std::sync::{Arc, Mutex, OnceLock};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore, EntryKind};
use hd_project::ModuleTable;

use crate::{CacheSection, ResultKey, lock};

/// The sections of a `check` entry that a row keeps: what a check of a
/// package reads.
const KEPT: [usize; 7] = [0, 1, 4, 5, 6, 8, 9];

/// The kinds of row, as `selfhost/src/graph/rows.hd` numbers them.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Check,
    Interface,
    Header,
}

struct Set {
    at: ResultKey,
    kind: Hash128,
    /// The record's bytes, and where those of its rows start.
    old: OnceLock<Option<(Arc<[u8]>, usize)>>,
}

impl Set {
    fn old(&self, store: &dyn CacheStore) -> Option<&(Arc<[u8]>, usize)> {
        self.old
            .get_or_init(|| {
                let bytes: Arc<[u8]> = self.at.place(self.kind).read(store)?.into();
                let mut r = Reader::new(&bytes);
                r.blob();
                let at = r.pos();
                r.ok().then_some((bytes, at))
            })
            .as_ref()
    }
}

pub(crate) struct Rows<'a> {
    store: &'a dyn CacheStore,
    /// Per package, the set of its modules and that of its units.
    sets: Vec<Set>,
    /// Per package, whether its set lists only some of its files.
    partial: Vec<bool>,
    /// By [`Kind`] and place, the rows that this run made.
    made: [Vec<OnceLock<Arc<[u8]>>>; 3],
    /// Per package, the key of the claim on its units that the run owes a put
    /// or an abandon.
    owed: Vec<Mutex<Option<Hash128>>>,
}

/// The blobs that `bytes[range]` is made of.
fn sections_in(bytes: &Arc<[u8]>, range: std::ops::Range<usize>) -> Option<Vec<CacheSection>> {
    let mut r = Reader::new(bytes.get(range.clone())?);
    let mut out = Vec::new();
    while !r.at_end() {
        let start = range.start + r.pos() + 4;
        let len = r.blob().len();
        if !r.ok() {
            return None;
        }
        out.push(CacheSection {
            bytes: Arc::clone(bytes),
            range: start..start + len,
        });
    }
    Some(out)
}

/// The blobs of a row of `bytes` alone.
pub(crate) fn sections(bytes: &Arc<[u8]>) -> Option<Vec<CacheSection>> {
    sections_in(bytes, 0..bytes.len())
}

/// A row of the blobs `sections`.
pub(crate) fn row(sections: &[impl AsRef<[u8]>]) -> Arc<[u8]> {
    let mut w = Writer::default();
    for section in sections {
        w.blob(section.as_ref());
    }
    w.bytes.into()
}

impl<'a> Rows<'a> {
    pub(crate) fn new(
        store: &'a dyn CacheStore,
        toolchain: Hash128,
        identities: &[(Hash128, bool)],
        kind: Hash128,
        table: &ModuleTable,
    ) -> Self {
        let kind = {
            let mut h = hd_base::StableHasher::new("rows-v5");
            h.hash(kind);
            h.finish()
        };
        let sets = identities
            .iter()
            .enumerate()
            .flat_map(|(p, &(key, _))| {
                [false, true].map(move |units| {
                    let mut record = hd_base::StableHasher::new("source-set-rows");
                    // A dependency supplies only its library, so its units'
                    // record is of its source set and its own identity, for
                    // every root and role. Every row still has its own keys
                    // (#3214).
                    if units && p != 0 {
                        record.str("dependency-units");
                        record.str(&table.identities[p]);
                    } else {
                        record.hash(kind);
                    }
                    record.u8(u8::from(units));
                    Set {
                        at: ResultKey { toolchain, key },
                        kind: record.finish(),
                        old: OnceLock::new(),
                    }
                })
            })
            .collect();
        let slots = |n: usize| (0..n).map(|_| OnceLock::new()).collect();
        let units = table.units.len();
        Self {
            store,
            sets,
            partial: identities.iter().map(|(_, partial)| *partial).collect(),
            made: [slots(table.modules.len()), slots(units), slots(units)],
            owed: identities.iter().map(|_| Mutex::default()).collect(),
        }
    }

    pub(crate) fn partial(&self, p: usize) -> bool {
        self.partial[p]
    }

    /// The key of the record of package `p`'s units.
    pub(crate) fn unit_record(&self, p: usize) -> Hash128 {
        let set = &self.sets[p * 2 + 1];
        set.at.entry(set.kind)
    }

    /// The index of set `at`'s record, empty when it has none.
    pub(crate) fn index(&self, at: usize) -> Vec<u8> {
        let old = self.sets.get(at).and_then(|set| set.old(self.store));
        old.map_or_default(|(bytes, _)| Reader::new(bytes).blob().to_vec())
    }

    /// The blobs of the row that set `at`'s record has at `range`.
    pub(crate) fn stored(
        &self,
        at: usize,
        range: &std::ops::Range<usize>,
    ) -> Option<Vec<CacheSection>> {
        let (bytes, start) = self.sets[at].old(self.store)?;
        sections_in(bytes, start + range.start..start + range.end)
    }

    /// The sections of the `check` entry that a module's row in set `at`
    /// keeps; the others are empty.
    pub(crate) fn check(
        &self,
        at: usize,
        range: &std::ops::Range<usize>,
    ) -> Option<Vec<CacheSection>> {
        let kept = self.stored(at, range)?;
        let empty = CacheSection {
            bytes: Arc::clone(&self.sets[at].old(self.store)?.0),
            range: 0..0,
        };
        let mut sections = vec![empty; KEPT[KEPT.len() - 1] + 1];
        (kept.len() == KEPT.len()).then(|| {
            for (index, section) in KEPT.into_iter().zip(kept) {
                sections[index] = section;
            }
            sections
        })
    }

    /// Holds the row of `sections`, the `check` entry of module `m`, and gives
    /// its length.
    pub(crate) fn make_check(&self, m: usize, sections: &[impl AsRef<[u8]>]) -> usize {
        let row = row(&KEPT.map(|i| sections.get(i).map_or(&[][..], AsRef::as_ref)));
        let len = row.len();
        self.make(Kind::Check, m, row);
        len
    }

    pub(crate) fn make(&self, kind: Kind, of: usize, row: Arc<[u8]>) {
        let _ = self.made[kind as usize][of].set(row);
    }

    pub(crate) fn made(&self, kind: Kind, of: usize) -> Option<&Arc<[u8]>> {
        self.made[kind as usize][of].get()
    }

    /// Writes set `at`'s record over its old one: `index`, and the bytes that
    /// `rows` gives the places of (`piece` of `selfhost/src/graph/job.hd`),
    /// unless they are what the old one has.
    pub(crate) fn write(&self, at: usize, index: &[u8], changed: bool, rows: &mut Reader<'_>) {
        let set = &self.sets[at];
        let old = set.old(self.store);
        let of_old = |r: &mut Reader<'_>| {
            let (from, len) = (r.u32() as usize, r.u32() as usize);
            let (bytes, start) = old?;
            bytes.get(start + from..start + from + len)
        };
        let mut w = Writer::default();
        w.blob(index);
        let mut changed = changed;
        for _ in 0..rows.count() {
            let bytes = match rows.u8() {
                0 => of_old(rows),
                kind => {
                    let of = rows.u32() as usize;
                    let made = self.made[usize::from(kind) - 1][of].get().map(|b| &**b);
                    if rows.u8() != 0 {
                        changed |= of_old(rows) != made;
                    }
                    made
                }
            };
            // ruled out: the loop names a row of the index it read, or one
            // that this run told it of.
            w.bytes.extend_from_slice(bytes.unwrap_or_default());
        }
        if changed {
            set.at.place(set.kind).write(self.store, &w.bytes);
        }
    }

    /// Claims package `p`'s units under `key`: waits for another run that has
    /// the claim. Whether this one has it now.
    pub(crate) fn claim(&self, p: usize, key: Hash128) -> bool {
        let owes = self.store.get(EntryKind::Graph, &key).is_none();
        if owes {
            *lock(&self.owed[p]) = Some(key);
        }
        owes
    }

    /// Ends the claim on package `p`'s units, whose record is written.
    pub(crate) fn release(&self, p: usize) {
        // Owed until put: a stop before it ends the claim at the drop.
        let mut owed = lock(&self.owed[p]);
        let Some(key) = *owed else {
            return;
        };
        let toolchain = self.sets[p * 2 + 1].at.toolchain;
        let entry = hd_cache::encode_entry(EntryKind::Graph, crate::LAYOUT, key, toolchain, 0, &[]);
        self.store.put(EntryKind::Graph, &key, &entry);
        *owed = None;
    }
}

/// A claim whose units' jobs did not all end ends with the run.
impl Drop for Rows<'_> {
    fn drop(&mut self) {
        for owed in &self.owed {
            if let Some(key) = lock(owed).take() {
                self.store.abandon(EntryKind::Graph, &key);
            }
        }
    }
}

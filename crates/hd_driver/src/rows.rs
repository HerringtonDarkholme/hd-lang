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

use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_project::ModuleTable;

use crate::CacheSection;
use crate::values::CachePlace;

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

/// A record: its key, and the bytes that the store had there, with where
/// those of its rows start.
type Set = (CachePlace, Option<(CacheSection, usize)>);

pub(crate) struct Rows<'a> {
    store: &'a dyn CacheStore,
    /// Per package, the record of its modules and that of its units, once the
    /// loop asked for them.
    sets: Vec<OnceLock<Set>>,
    /// By [`Kind`] and place, the rows that this run made.
    made: [Vec<OnceLock<Arc<[u8]>>>; 3],
}

/// The blobs that `bytes[range]` is made of.
pub(crate) fn sections_in(
    bytes: &Arc<[u8]>,
    range: std::ops::Range<usize>,
) -> Option<Vec<CacheSection>> {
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

/// The sections of a `check` entry, those that a row `kept` in their places.
fn spread(kept: Vec<CacheSection>) -> Option<Vec<CacheSection>> {
    (kept.len() == KEPT.len()).then_some(())?;
    let empty = CacheSection {
        bytes: Arc::clone(&kept[0].bytes),
        range: 0..0,
    };
    let mut sections = vec![empty; KEPT[KEPT.len() - 1] + 1];
    for (index, section) in KEPT.into_iter().zip(kept) {
        sections[index] = section;
    }
    Some(sections)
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
    pub(crate) fn new(store: &'a dyn CacheStore, table: &ModuleTable) -> Self {
        fn slots<T>(n: usize) -> Vec<OnceLock<T>> {
            (0..n).map(|_| OnceLock::new()).collect()
        }
        let units = table.units.len();
        Self {
            store,
            sets: slots(2 * table.packages.len()),
            made: [slots(table.modules.len()), slots(units), slots(units)],
        }
    }

    /// The index of set `at`'s record, which is under `key`; empty when there
    /// is none.
    pub(crate) fn index(&self, at: usize, toolchain: Hash128, key: Hash128) -> Vec<u8> {
        let Some(set) = self.sets.get(at) else {
            return Vec::new();
        };
        let (_, old) = set.get_or_init(|| {
            let place = CachePlace::new(toolchain, key, false);
            let old = place.held(self.store).and_then(|bytes| {
                let mut r = Reader::new(&bytes);
                r.blob();
                let at = r.pos();
                r.ok().then_some((bytes, at))
            });
            (place, old)
        });
        (old.as_ref()).map_or_default(|(bytes, _)| Reader::new(bytes).blob().to_vec())
    }

    fn old(&self, at: usize) -> Option<&(CacheSection, usize)> {
        self.sets.get(at)?.get()?.1.as_ref()
    }

    /// The blobs of the row that set `at`'s record has at `range`.
    pub(crate) fn stored(
        &self,
        at: usize,
        range: &std::ops::Range<usize>,
    ) -> Option<Vec<CacheSection>> {
        let (record, start) = self.old(at)?;
        let row = start + range.start..start + range.end;
        record.get(row.clone())?;
        let first = record.range.start;
        sections_in(&record.bytes, first + row.start..first + row.end)
    }

    /// The sections of the `check` entry that a module's row in set `at`
    /// keeps; the others are empty.
    pub(crate) fn check(
        &self,
        at: usize,
        range: &std::ops::Range<usize>,
    ) -> Option<Vec<CacheSection>> {
        spread(self.stored(at, range)?)
    }

    /// Holds the row of `sections`, the `check` entry of module `m`, and gives
    /// its length and [`Rows::check`] of it.
    pub(crate) fn make_check(
        &self,
        m: usize,
        sections: &[CacheSection],
    ) -> Option<(usize, Vec<CacheSection>)> {
        let row = row(&KEPT.map(|i| sections.get(i).map_or(&[][..], |s| s)));
        let kept = spread(self::sections(&row)?)?;
        let len = row.len();
        self.make(Kind::Check, m, row);
        Some((len, kept))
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
        // ruled out: the loop reads a record before it writes one.
        let Some((place, old)) = self.sets.get(at).and_then(OnceLock::get) else {
            return;
        };
        let of_old = |r: &mut Reader<'_>| {
            let (from, len) = (r.u32() as usize, r.u32() as usize);
            let (bytes, start) = old.as_ref()?;
            bytes.get(start + from..start + from + len)
        };
        let mut changed = changed;
        let mut pieces = Vec::new();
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
            pieces.push(bytes.unwrap_or_default());
        }
        if !changed {
            return;
        }
        let mut w = Writer::default();
        w.blob(index);
        for bytes in pieces {
            w.bytes.extend_from_slice(bytes);
        }
        place.write(self.store, &w.bytes);
    }
}

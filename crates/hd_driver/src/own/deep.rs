//! The rows of deep types (`pkg.types.wire.Deep`). A body names a type at every
//! eighth level of nesting by the hash of its row, so that the bodies of a nest
//! are not each written with all the levels below them. A body comes after the
//! rows that its reader was not told of, in both directions. Each row has
//! an entry of its own, since many entries' bodies name it: git's objects.
//!
//! Cost: one entry and one map row per such type; none for a program whose
//! types nest less.

use super::super::{Env, Run, lock};
use crate::tir::body::{Body, HEADER};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, HashMap, HashSet, hash128};
use hd_cache::EntryKind;
use hd_types::wire::{Tables, Told};
use std::sync::Arc;

impl Run<'_> {
    /// Reads the rows that a stage tells before a body, and keeps each for this
    /// build and the next. `None` when they do not read.
    pub(crate) fn learn_deep(&self, r: &mut Reader<'_>, told: &mut Told) -> Option<()> {
        for _ in 0..r.count() {
            let (hash, row) = (r.hash(), r.blob());
            if !r.ok() || hash128(row) != hash {
                return None;
            }
            told.deep.insert(hash);
            if !lock(&self.deep).contains_key(&hash) {
                self.put(EntryKind::Deep, hash, &[row]);
                lock(&self.deep).insert(hash, row.into());
            }
        }
        r.ok().then_some(())
    }

    /// The body of `item` that a stage tells, after its rows.
    pub(crate) fn told_body(
        &self,
        item: DefId,
        r: &mut Reader<'_>,
        told: &mut Told,
    ) -> Option<Body> {
        self.learn_deep(r, told)?;
        Body::of(item, r.blob())
    }

    /// Writes the rows that a reader of `tables` needs, at any depth of their
    /// types, but those `had` holds, which then has them too. A row the build
    /// lacks is left out, and its reader asks for it. Cost: a walk of the
    /// tables and of those rows; a caller leaves out a body that names no deep
    /// type ([`tables_of`]).
    pub(crate) fn tell_deep<'b>(
        &self,
        tables: impl Iterator<Item = &'b [u8]>,
        had: &mut HashSet<Hash128>,
        w: &mut Writer,
    ) {
        let mut asked = Vec::new();
        for tables in tables {
            asked.extend(named_in(tables).unwrap_or_default());
        }
        let mut rows = Vec::new();
        while let Some(hash) = asked.pop() {
            if had.contains(&hash) {
                continue;
            }
            let Some(row) = lock(&self.deep).get(&hash).map(Arc::clone) else {
                continue;
            };
            had.insert(hash);
            asked.extend(named_in(&row).unwrap_or_default());
            rows.push((hash, row));
        }
        w.len_of(&rows);
        for (hash, row) in &rows {
            w.hash(*hash);
            w.blob(row);
        }
    }

    /// The row under `hash` that the store has.
    fn stored_deep(&self, hash: Hash128) -> Option<Arc<[u8]>> {
        let [row] = <[_; 1]>::try_from(self.fetch(EntryKind::Deep, hash)?).ok()?;
        Some((*row).into())
    }

    /// [`Self::has_deep_rows`] of a stored body.
    pub(super) fn has_deep(&self, wire: &[u8]) -> bool {
        (wire.get(HEADER..)).is_some_and(|tables| self.has_deep_rows(tables))
    }

    /// Whether every deep type that stored tables name, at any depth, has its
    /// row: the store drops entries one by one, so a body may outlive them.
    /// Cost: a walk of the tables' rows, and one of each row this build has not
    /// had yet.
    pub(super) fn has_deep_rows(&self, tables: &[u8]) -> bool {
        let Some(mut asked) = named_in(tables) else {
            return false;
        };
        // Kept once all are there, so that a row in the map has those it names.
        let mut found = HashMap::default();
        while let Some(hash) = asked.pop() {
            if found.contains_key(&hash) || lock(&self.deep).contains_key(&hash) {
                continue;
            }
            let Some(row) = self.stored_deep(hash) else {
                return false;
            };
            let Some(inner) = named_in(&row) else {
                return false;
            };
            asked.extend(inner);
            found.insert(hash, row);
        }
        lock(&self.deep).extend(found);
        true
    }
}

/// The tables of `body`, where they name a deep type.
pub(crate) fn tables_of(body: &Body) -> Option<&[u8]> {
    body.names_deep().then(|| &body.bytes()[HEADER..])
}

/// The hashes that the tables at the start of `bytes` name types by.
fn named_in(bytes: &[u8]) -> Option<Vec<Hash128>> {
    Tables::hashes(&mut Reader::new(bytes))
}

impl Env<'_> {
    /// The row that a `deep_take` question asks for, which no body it was given
    /// came with; empty for none.
    pub(crate) fn deep_answer(&self, bytes: &[u8]) -> Vec<u8> {
        let hash = Reader::new(bytes).hash();
        let row = lock(&self.run.deep).get(&hash).map(Arc::clone);
        row.map_or_default(|row| row.to_vec())
    }
}

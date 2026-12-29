//! What the jobs that judge several checked modules together ask for
//! (`selfhost/src/check/together.hd`): the part of each module of its `check`
//! entry, so a module taken from the cache is judged with the rest, and no
//! verdict is kept under one module's key.

use hd_base::Stage;
use hd_base::wire::{Reader, Writer};

use crate::{CheckOut, Run, lock, u32_of};

/// What a check found of a module, in bits
/// (`selfhost/src/graph/together.hd`).
pub(crate) mod is {
    pub(crate) const ERRORS: u8 = 2;
    pub(crate) const INITIALIZES: u8 = 64;
}

impl CheckOut {
    /// What orders the statements of a module cycle and judges the crossing
    /// closures, and what [`crate::BodyFacts`] reads.
    pub(crate) const FLOW: usize = 5;
    pub(crate) const STARTS: usize = 4;
    pub(crate) const DEBUGS: usize = 6;
    pub(crate) const JOINT: usize = 8;
    pub(crate) const BINDINGS: usize = 10;

    pub(crate) fn has_errors(&self) -> bool {
        self.found & is::ERRORS != 0
    }

    /// Whether the module has an initialization, known without reading the
    /// entry's bodies.
    pub(crate) fn initializes(&self) -> bool {
        self.found & is::INITIALIZES != 0
    }
}

impl Run<'_> {
    /// The answer to `flow M` or `joint M`: the sections 5 and 8 of the entry
    /// of the module at the place `m`.
    pub(super) fn part_of(&self, question: &str, m: &str) -> Vec<u8> {
        let section = if question == "flow" {
            CheckOut::FLOW
        } else {
            CheckOut::JOINT
        };
        (m.parse()).map_or_default(|m| self.check_part(m, section).to_vec())
    }

    /// The answer to `parts SECTION [root|sound]`: every module with a
    /// non-empty section `SECTION` matching the optional filter, as `(m, bytes)`.
    pub(super) fn parts_answer(&self, key: &str) -> Vec<u8> {
        let mut words = key.split(' ');
        let Some(section) = words.next().and_then(|s| s.parse::<usize>().ok()) else {
            return Vec::new();
        };
        let filter = words.next();
        let found: Vec<(usize, &[u8])> = (0..self.check.len())
            .filter_map(|m| {
                if matches!(filter, Some("root" | "sound")) && self.table.modules[m].package != 0 {
                    return None;
                }
                if filter == Some("sound") {
                    let c = self.check[m].get().and_then(Option::as_ref)?;
                    if c.has_errors() {
                        return None;
                    }
                }
                let bytes = self.check_part(m, section);
                let some = match section {
                    CheckOut::STARTS => bytes.iter().any(|&b| b != 0),
                    CheckOut::DEBUGS => Reader::new(bytes).count() > 0,
                    _ => !bytes.is_empty(),
                };
                some.then_some((m, bytes))
            })
            .collect();
        let mut w = Writer::default();
        w.len_of(&found);
        for (m, bytes) in found {
            w.u32(u32_of(m));
            w.blob(bytes);
        }
        w.bytes
    }

    /// The section `number` of what the run has of module `m`'s check; empty
    /// when it has none.
    pub(crate) fn check_part(&self, m: usize, number: usize) -> &[u8] {
        let checked = self.check.get(m).and_then(|check| check.get()?.as_ref());
        checked
            .and_then(|c| c.sections.get(number))
            .map_or(&[], |s| s)
    }

    /// Counts a part of the package's record that this run computed instead of
    /// reading it.
    pub(crate) fn computed(&self, s: Stage) {
        *lock(&self.counters)
            .parts_computed
            .entry(s.name())
            .or_default() += 1;
    }
}

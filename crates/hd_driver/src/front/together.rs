//! What the jobs that judge several checked modules together ask for
//! (`selfhost/src/check/together.hd`): the part of each module of its `check`
//! entry, so a module taken from the cache is judged with the rest, and no
//! verdict is kept under one module's key.

use hd_base::Stage;

use crate::{CheckOut, Run, lock};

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
    pub(crate) const C_TABLES: usize = 9;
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

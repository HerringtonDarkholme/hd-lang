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
        let checked = m
            .parse()
            .ok()
            .and_then(|m: usize| self.check.get(m)?.get()?.as_ref());
        checked.map_or_default(|c| {
            if question == "flow" {
                &c.flow
            } else {
                &c.joint
            }
            .to_vec()
        })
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

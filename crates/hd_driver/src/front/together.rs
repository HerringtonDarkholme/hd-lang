//! The jobs that judge several checked modules together
//! (`selfhost/src/check/together.hd`): the loop says which and when, and each
//! is a task. A job reads the part of each module from its `check` entry, so a
//! module taken from the cache is judged with the rest, and no verdict is kept
//! under one module's key.

use hd_base::Stage;

use super::graph::Ended;
use super::reported::Found;
use crate::{CheckOut, Run, lock};

/// What a check found of a module, in bits
/// (`selfhost/src/graph/together.hd`).
pub(crate) mod is {
    pub(crate) const ERRORS: u8 = 2;
    pub(crate) const INITIALIZES: u8 = 64;
    pub(crate) const REPORTS: u8 = 128;
}

/// What a job found: per error the module that its places are in and a row as
/// in a `check` entry, and the runs of an order.
pub(crate) type Judged = (Vec<(usize, Vec<u8>)>, Vec<u8>);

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
    /// That the check of module `m` ended; `row` is the length of the row that
    /// the run holds of it now, if any.
    pub(crate) fn check_ended(&self, m: usize, row: Option<usize>) -> Ended {
        let checked = self.check[m].get().and_then(Option::as_ref);
        Ended::Checked(m, checked.map_or(0, |c| c.found), row)
    }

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

    /// Runs the job `k` of the loop, and reports what it finds.
    pub(crate) fn judge(&self, k: usize) -> Ended {
        let line = lock(&self.looping.judges).remove(&k).unwrap_or_default();
        let stage = match line.split(' ').next() {
            Some("order") => Stage::InitOrder,
            Some("apart") => Stage::Coherence,
            _ => Stage::PackageResult,
        };
        if stage != Stage::PackageResult {
            self.computed(stage);
        }
        let judged = (self.files.stages.hold(None, None)).and_then(|mut instance| {
            self.answering(&mut instance, |instance, serve| {
                instance.together(stage, line.into_bytes(), serve)
            })
        });
        let runs = self.stage(stage, judged).and_then(|(errors, runs)| {
            for (m, row) in &errors {
                self.found(Found::Together, *m, row, true);
            }
            errors.is_empty().then_some(runs)
        });
        Ended::Judged(k, runs)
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

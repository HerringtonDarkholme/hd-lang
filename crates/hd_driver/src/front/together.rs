//! The jobs that judge several checked modules together
//! (`selfhost/src/check/together.hd`): the loop says which and when, and each
//! is a task. A job reads the part of each module from its `check` entry, so a
//! module taken from the cache is judged with the rest, and no verdict is kept
//! under one module's key.

use hd_base::wire::Reader;
use hd_base::{HashSet, NotImplemented, Stage};
use hd_diag::DiagBuf;

use super::graph::Ended;
use crate::{CheckOut, Run, lock};

/// What a check found of a module, in bits
/// (`selfhost/src/graph/together.hd`).
mod found {
    pub(super) const CHECKED: u8 = 1;
    pub(super) const ERRORS: u8 = 2;
    pub(super) const STATEMENTS: u8 = 4;
    pub(super) const CROSSING: u8 = 8;
    pub(super) const PART: u8 = 16;
    pub(super) const PLACES: u8 = 32;
}

/// What a job found: per error the module that its places are in and a row as
/// in a `check` entry, and the runs of an order.
pub(crate) type Judged = (Vec<(usize, Vec<u8>)>, Vec<u8>);

impl CheckOut {
    /// Whether the module has an error, and what the jobs would read of it.
    fn found(&self) -> u8 {
        let mut flow = Reader::new(&self.flow);
        let mut joint = Reader::new(&self.joint);
        let some = |r: &mut Reader<'_>| !r.at_end() && r.count() > 0;
        let (statements, crossing) = (some(&mut flow), some(&mut flow));
        let places = if self.joint.is_empty() {
            0
        } else {
            joint.count()
        };
        for _ in 0..places * 4 {
            joint.u32();
        }
        let part = !joint.at_end() && !joint.blob().is_empty();
        [
            (found::ERRORS, self.has_errors),
            (found::STATEMENTS, statements),
            (found::CROSSING, crossing),
            (found::PART, part),
            (found::PLACES, places > 0),
        ]
        .iter()
        .filter(|(_, on)| *on)
        .fold(found::CHECKED, |all, (bit, _)| all | bit)
    }
}

impl Run<'_> {
    /// That the check of module `m` ended; `row` is the length of the row that
    /// the run holds of it now, if any.
    pub(crate) fn check_ended(&self, m: usize, row: Option<usize>) -> Ended {
        let checked = self.check[m].get().and_then(Option::as_ref);
        Ended::Checked(m, checked.map_or(0, CheckOut::found), row)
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
        let runs = self.stage(stage, judged.and_then(|judged| self.told(stage, judged)));
        Ended::Judged(k, runs.flatten())
    }

    /// Reports the errors of a job; its runs without one.
    fn told(
        &self,
        stage: Stage,
        (errors, runs): Judged,
    ) -> Result<Option<Vec<u8>>, NotImplemented> {
        if errors.is_empty() {
            return Ok(Some(runs));
        }
        let rows: Option<Vec<_>> = (errors.iter())
            .map(|(m, row)| (*m < self.table.modules.len()).then(|| self.check_rows(*m, row))?)
            .collect();
        let rows = rows.ok_or_else(|| {
            NotImplemented::bug(stage, "an error of several modules does not read")
        })?;
        let mut diags = lock(&self.diags);
        // A module with a `tests:` block is judged alone too.
        let place = |d: &DiagBuf| -> Vec<_> {
            (d.code.iter().zip(&d.primary))
                .map(|(code, at)| (code.as_str(), at.file, at.lo, at.hi))
                .collect()
        };
        let before: HashSet<_> = place(&diags).into_iter().collect();
        for row in rows {
            if !place(&row).iter().any(|at| before.contains(at)) {
                diags.append(&row);
            }
        }
        Ok(None)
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

//! What the jobs of a run found: kept as each gave it until the last is done,
//! when one job (`selfhost/src/check/reported.hd`) places all of it in the
//! run's files.

use hd_base::diag::DiagBuf;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, NodeIdx, NotImplemented, SliceSort as _, Span, Stage, StageResult};

use crate::{BuildProfile, CheckOut, Run, lock, u32_of};

/// What an entry of the job holds, in the order that the job takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Found {
    /// The errors of a unit's interface, or of its uses.
    Unit,
    /// The rows of a module's check.
    Check,
    /// What the linter found in a module.
    Lint,
    /// An error of several modules together.
    Together,
    /// Where a module names `dbg`, in a release build.
    Released,
    /// Where a module of a fetched package does.
    Fetched,
    /// The slot of a declaration.
    Declared,
    /// A node of a module's syntax.
    Node,
    /// What the parse of a file reports.
    Parse,
}

type Entry = (Found, usize, Vec<u8>);

/// What no job placed yet.
#[derive(Default)]
pub(crate) struct Unplaced {
    entries: Vec<Entry>,
    errors: bool,
}

impl Run<'_> {
    /// Keeps the rows that a job found of the unit or module `at`; `errors`
    /// says whether one is an error. The report reads the files they are in.
    pub(crate) fn found(&self, what: Found, at: usize, rows: &[u8], errors: bool) {
        if Reader::new(rows).count() == 0 {
            return;
        }
        if what == Found::Unit {
            for m in &self.table.units[at].modules {
                self.files.found(m.idx());
            }
        } else {
            self.files.found(at);
        }
        let mut unplaced = lock(&self.unplaced);
        unplaced.errors |= errors;
        unplaced.entries.push((what, at, rows.to_vec()));
    }

    /// Whether the run has an error, placed or not.
    pub(crate) fn has_errors(&self) -> bool {
        lock(&self.unplaced).errors || lock(&self.diags).has_errors()
    }

    /// Reports what the run found. Cost: one job, none for a run that found
    /// nothing.
    pub(crate) fn report_found(&self) {
        let mut entries = std::mem::take(&mut *lock(&self.unplaced)).entries;
        entries.extend(self.debugs());
        if entries.is_empty() {
            return;
        }
        // The jobs end in any order.
        entries.sort_stable_by_key(|(what, at, _)| (*what, *at));
        let Some(placed) = self.stage(Stage::PackageResult, self.placed(&entries)) else {
            return;
        };
        for ((what, _, _), rows) in entries.iter().zip(placed) {
            if matches!(what, Found::Lint | Found::Fetched) {
                lock(&self.analysis_diags).append(&rows);
            } else {
                lock(&self.diags).append(&rows);
            }
        }
    }

    /// The references to `dbg` that the run reports: those of the user's own
    /// code in a release build (`module.dbg.release`), and those of a fetched
    /// package when the run lints. Only a program goal builds in release; a
    /// test run keeps the test profile.
    fn debugs(&self) -> impl Iterator<Item = Entry> {
        let std = self.table.packages.len() - 1;
        let released = self.build_profile == BuildProfile::Release;
        (0..self.check.len()).filter_map(move |m| {
            let refs = self.check_part(m, CheckOut::DEBUGS);
            (Reader::new(refs).count() > 0).then_some(())?;
            let package = usize::from(self.table.modules[m].package);
            let what = if self.fetched.get(package).copied().unwrap_or(false) {
                self.lints.then_some(Found::Fetched)
            } else {
                (released && package != std).then_some(Found::Released)
            };
            Some((what?, m, refs.to_vec()))
        })
    }

    /// Where the declaration `def` is.
    pub(crate) fn declaration(&self, def: DefId) -> Option<Span> {
        let mut tables = self.blank();
        let row = tables.def(def);
        let mut head = Writer::default();
        tables.write(&mut head);
        let mut slot = Writer::default();
        slot.u32(0);
        slot.blob(&head.bytes);
        slot.u32(row);
        self.place(Found::Declared, 0, slot.bytes)
    }

    /// Where the node `node` of module `m`'s syntax is.
    pub(crate) fn node(&self, m: usize, node: NodeIdx) -> Option<Span> {
        self.place(Found::Node, m, node.raw().to_le_bytes().to_vec())
    }

    /// The place of what the one entry `what` of `at` holds.
    fn place(&self, what: Found, at: usize, bytes: Vec<u8>) -> Option<Span> {
        let placed = self.placed(&[(what, at, bytes)]);
        let placed = self.stage(Stage::PackageResult, placed)?.pop()?;
        placed.rows().next().map(|row| row.primary)
    }

    /// The rows of each of `entries`, placed.
    fn placed(&self, entries: &[Entry]) -> StageResult<Vec<DiagBuf>> {
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"report\n");
        job.len_of(entries);
        for (what, at, bytes) in entries {
            job.u8(*what as u8);
            job.u32(u32_of(*at));
            job.blob(bytes);
        }
        let mut instance = self.files.stages.hold()?;
        let answer = self.answering(&mut instance, |instance, serve| {
            instance.package("report", job.bytes, serve)
        })?;
        let mut r = Reader::new(&answer);
        let all = entries.iter().map(|_| DiagBuf::read(&mut r)).collect();
        if r.ok() && r.at_end() {
            return Ok(all);
        }
        let why = "the placed rows do not read";
        Err(NotImplemented::bug(Stage::PackageResult, why))
    }
}

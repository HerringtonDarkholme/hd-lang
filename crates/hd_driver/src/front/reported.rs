//! What the jobs of a run found: kept as each gave it until the last is done,
//! when one job (`selfhost/src/check/reported.hd`) places all of it in the
//! run's files.

use hd_base::diag::DiagBuf;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, NodeIdx, NotImplemented, Span, Stage, StageResult};

use crate::{Run, lock, u32_of};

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
    /// The slot of a declaration.
    Declared = 6,
    /// A node of a module's syntax.
    Node = 7,
    /// What the parse of a file reports.
    Parse = 8,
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
        let entries = std::mem::take(&mut *lock(&self.unplaced)).entries;
        let has_debugs = self.any_debugs.load(std::sync::atomic::Ordering::Relaxed);
        if entries.is_empty() && !has_debugs {
            return;
        }
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"report_all\n");
        write_entries(&mut job, &entries);
        let Some(answer) = self.stage(Stage::PackageResult, self.package_job("report", job.bytes))
        else {
            return;
        };
        let mut r = Reader::new(&answer);
        let (diags, lints) = (DiagBuf::read(&mut r), DiagBuf::read(&mut r));
        if !(r.ok() && r.at_end()) {
            let bug = NotImplemented::bug(Stage::PackageResult, "the placed rows do not read");
            self.stage::<()>(Stage::PackageResult, Err(bug));
            return;
        }
        lock(&self.diags).append(&diags);
        lock(&self.analysis_diags).append(&lints);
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
        let mut job = Writer::default();
        job.bytes.extend_from_slice(b"report\n");
        write_entries(&mut job, &[(what, at, bytes)]);
        let answer = self.stage(Stage::PackageResult, self.package_job("report", job.bytes))?;
        let mut r = Reader::new(&answer);
        let placed = DiagBuf::read(&mut r);
        let ok: StageResult<()> = if r.ok() && r.at_end() {
            Ok(())
        } else {
            Err(NotImplemented::bug(
                Stage::PackageResult,
                "the placed rows do not read",
            ))
        };
        self.stage(Stage::PackageResult, ok)?;
        placed.rows().next().map(|row| row.primary)
    }
}

fn write_entries(w: &mut Writer, entries: &[Entry]) {
    w.len_of(entries);
    for (what, at, bytes) in entries {
        w.u8(*what as u8);
        w.u32(u32_of(*at));
        w.blob(bytes);
    }
}

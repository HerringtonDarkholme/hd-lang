//! What the jobs of a run found: kept as each gave it until the last is done,
//! when one job (`selfhost/src/check/reported.hd`) places all of it in the
//! run's files.

use hd_base::diag::{Code, DiagBuf, FixSafety, Severity};
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, FileId, NodeIdx, NotImplemented, SliceSort as _, Span, Stage, StageResult};
use hd_types::wire::TableWriter;

use crate::{BuildProfile, Run, lock, u32_of};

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
        let Some(placed) = self.stage(
            Stage::PackageResult,
            self.placed(&entries, |r| Some(rows(r))),
        ) else {
            return;
        };
        for ((what, at, _), rows) in entries.iter().zip(placed) {
            if matches!(what, Found::Lint | Found::Fetched) {
                self.keep_findings(*at, rows);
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
        (self.dbg_refs.iter().enumerate()).filter_map(move |(m, refs)| {
            let refs = refs.get().filter(|refs| Reader::new(refs).count() > 0)?;
            let package = usize::from(self.table.modules[m].package);
            let what = if self.fetched.get(package).copied().unwrap_or(false) {
                self.lints.is_some().then_some(Found::Fetched)
            } else {
                (released && package != std).then_some(Found::Released)
            };
            Some((what?, m, refs.to_vec()))
        })
    }

    /// Where the declaration `def` is.
    pub(crate) fn declaration(&self, def: DefId) -> Option<Span> {
        let mut tables = TableWriter::new(&self.pool, &self.paths, &self.syms);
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
        let at = self.placed(&[(what, at, bytes)], |r| {
            (r.count() == 1 && r.str().is_empty() && r.u8() == 0).then_some(())?;
            let at = place(r);
            let _ = (r.str(), r.count(), r.count());
            Some(at)
        });
        self.stage(Stage::PackageResult, at)?.pop()
    }

    /// What `read` reads of the answer to each of `entries`.
    fn placed<T>(
        &self,
        entries: &[Entry],
        mut read: impl FnMut(&mut Reader<'_>) -> Option<T>,
    ) -> StageResult<Vec<T>> {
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
        let all: Option<Vec<T>> = entries.iter().map(|_| read(&mut r)).collect();
        all.filter(|_| r.ok() && r.at_end())
            .ok_or_else(|| NotImplemented::bug(Stage::PackageResult, "the placed rows do not read"))
    }
}

fn place(r: &mut Reader<'_>) -> Span {
    Span {
        file: FileId::from_raw(r.u32()),
        lo: r.u32(),
        hi: r.u32(),
    }
}

/// Reads the rows of an entry (`write_row` of
/// `selfhost/src/check/reported.hd`).
fn rows(r: &mut Reader<'_>) -> DiagBuf {
    let mut buf = DiagBuf::default();
    for _ in 0..r.count() {
        let code = Code::named(r.str());
        let severity = if r.u8() == 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        let at = place(r);
        buf.push(code, severity, at, r.str());
        for _ in 0..r.count() {
            let at = place(r);
            buf.add_label(at, r.str());
        }
        for _ in 0..r.count() {
            let title = r.str();
            let safety = if r.u8() == 0 {
                FixSafety::Exact
            } else {
                FixSafety::Suggestion
            };
            let edits: Vec<(Span, &str)> = (0..r.count()).map(|_| (place(r), r.str())).collect();
            buf.add_fix(title, safety, &edits);
        }
    }
    buf
}

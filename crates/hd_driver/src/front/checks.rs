//! The checks of a module: its key, its bodies, its `check` entry, and the
//! package's result over all of them.

use hd_base::work::{Counter, add};
use hd_base::{FileId, Span};

use super::{
    Arc, CacheSection, CheckOut, CheckOutput, EntryKind, Found, Goal, Hash128, NotImplemented,
    Plans, Reader, Run, Stage, UnitJob, Writer, is, join_sections, lock, u32_of,
};
use crate::Owed;
use crate::rows::sections_in;

/// The kinds of the entries that a job names.
fn kind_of(name: &str) -> Option<EntryKind> {
    [
        EntryKind::Parse,
        EntryKind::Check,
        EntryKind::Lint,
        EntryKind::Uses,
        EntryKind::Graph,
    ]
    .into_iter()
    .find(|kind| kind.as_str() == name)
}

/// The sections of a `check` entry ([`join_sections`]), in its allocation.
fn entry_sections(entry: &Arc<[u8]>) -> Option<Vec<CacheSection>> {
    sections_in(entry, size_of::<u32>()..entry.len())
}

impl Run<'_> {
    pub(super) fn key_of(&self, m: usize, key: Hash128) {
        let path = self.table.modules[m].path.clone();
        lock(&self.counters).check_keys.insert(path, key);
    }

    /// The answer to what the check of a module asks, or `None` for another
    /// question.
    pub(crate) fn check_answer<'a>(
        &'a self,
        job: &mut UnitJob<'a>,
        line: &str,
        told: &[u8],
    ) -> Option<Vec<u8>> {
        let words: Vec<&str> = line.split(' ').collect();
        let module = |word: &str| (word.parse().ok()).filter(|m| *m < self.check.len());
        let hash = |word: &str| u128::from_str_radix(word, 16).map_or_default(Hash128);
        match words[..] {
            ["row", m, at, len, key] => {
                let at = (at.parse().ok()).zip(len.parse().ok());
                return Some(self.take_row(module(m)?, at?, hash(key)));
            }
            ["stored", m, key] => {
                let (m, key) = (module(m)?, hash(key));
                let Some(sections) = self.lookup(EntryKind::Check, key) else {
                    job.owed.push(self.owed(EntryKind::Check, key));
                    return Some(Vec::new());
                };
                if sections.is_empty() {
                    return Some(vec![0]);
                }
                let row = self.record_row(m, &sections).map(|(len, _)| len);
                // One allocation for the module, without the store's.
                return Some(self.hold_entry(m, join_sections(&sections).into(), row));
            }
            ["held", m, key] => {
                let key = (key != "-").then(|| hash(key));
                return Some(self.keep_check(module(m)?, key, told));
            }
            ["entry", kind, key] => {
                let (kind, key) = (kind_of(kind)?, hash(key));
                let parts = self.lookup(kind, key);
                if parts.is_none() {
                    job.owed.push(self.owed(kind, key));
                }
                return Some(parts.map_or_default(|parts| {
                    let part = parts.first().map_or(&[][..], AsRef::as_ref);
                    [&[1], part].concat()
                }));
            }
            ["put", kind, key] => {
                let part = [told];
                let parts = if told.is_empty() { &[][..] } else { &part };
                self.put(kind_of(kind)?, hash(key), parts);
            }
            ["found", what, at] => {
                let (kind, errors) = match what {
                    "unit" => (Found::Unit, true),
                    "parse" => (Found::Parse, true),
                    "together" => (Found::Together, true),
                    "lint" => (Found::Lint, false),
                    _ => (Found::Check, what == "errors"),
                };
                let at: usize = at.parse().ok()?;
                if what == "parse" {
                    let clean = Reader::new(told).count() == 0;
                    let _ = self.clean.get(at)?.set(clean);
                    let path = self.table.modules[at].path.clone();
                    lock(&self.counters).parsed.push(path);
                }
                self.found(kind, at, told, errors);
            }
            ["uses", m] => {
                let _ = self.told[module(m)?].set(told.to_vec());
            }
            ["stop", m, kind, lo, hi] => {
                let (m, what) = (module(m)?, String::from_utf8_lossy(told).into_owned());
                let file = FileId::from_raw(u32_of(m));
                let (lo, hi) = (lo.parse().unwrap_or(0), hi.parse().unwrap_or(0));
                if kind == "form" {
                    let stop = NotImplemented::new(Stage::Body, what).at(Span { file, lo, hi });
                    lock(&self.unsupported).insert(m, stop);
                } else {
                    self.stage::<()>(Stage::Body, Err(NotImplemented::bug(Stage::Body, what)));
                }
            }
            ["poison", _] => {
                let path = String::from_utf8_lossy(told).into_owned();
                lock(&self.unexplained_poison).get_or_insert(path);
            }
            ["errors"] => {
                return Some(if self.has_errors() {
                    vec![1]
                } else {
                    Vec::new()
                });
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    /// The end of the claim on an entry that a job found missing, unless the
    /// job put it by then.
    fn owed(&self, kind: EntryKind, key: Hash128) -> Owed<'_> {
        Owed {
            store: self.host.store,
            kind,
            key,
        }
    }

    /// Takes the row of module `m` at `at` in its set's record, which `key`
    /// found. Its file parses, or it had no row.
    pub(super) fn take_row(&self, m: usize, at: (usize, usize), key: Hash128) -> Vec<u8> {
        let set = usize::from(self.table.modules[m].package) * 2;
        let Some(sections) = self.rows.check(set, &(at.0..at.0 + at.1)) else {
            return Vec::new();
        };
        self.key_of(m, key);
        let _ = self.clean[m].set(true);
        self.hold_check(m, sections, None, None)
    }

    /// Takes what a check gave of module `m`, `given` (`Given.written` of
    /// `selfhost/src/check/kept.hd`), and stores its entry under `key`.
    fn keep_check(&self, m: usize, key: Option<Hash128>, given: &[u8]) -> Vec<u8> {
        let mut r = Reader::new(given);
        let sections: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        let entry = &given[..r.pos()];
        add(Counter::StageBodies, u64::from(r.u32()));
        let whole = (r.u8() != 0).then(|| (r.blob(), r.blob()));
        if crate::tir_view::PRINTS && !self.host.render_tir.is_empty() {
            self.note_tir(&sections, whole);
        }
        if let Some(key) = key {
            self.put(EntryKind::Check, key, &sections);
        }
        lock(&self.counters)
            .modules_checked
            .push(self.table.modules[m].path.clone());
        let entry: Arc<[u8]> = entry.into();
        // Like rustc's should_codegen, gate the work on the requested output.
        // Fresh bodies recorded closure origins during checking, so a row is
        // enough unless the run gives positions. A fetched entry still supplies
        // those locations to other modules' diagnostics.
        let row = (key.is_some())
            .then(|| self.record_row(m, &entry_sections(&entry).unwrap_or_default()))
            .flatten();
        match row {
            Some((len, kept)) if self.check_output != CheckOutput::DiagnosticsAndPositions => {
                self.hold_check(m, kept, None, Some(len))
            }
            row => self.hold_entry(m, entry, row.map(|(len, _)| len)),
        }
    }

    /// The member steps of the templates that module `m` declares
    /// (`docs/compiler/type-checking.md` (trait solver) §3.9), which one job of the
    /// front stage checks, over what the module's unit uses. No step depends
    /// on another template's plan. One whose body has an error, which its
    /// module reports, has no plan.
    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let job = format!("goal plans {} 0 {m}", module.unit.idx()).into_bytes();
        let given =
            self.serving(|instance, serve| instance.plans(&self.paths, &module.path, job, serve));
        (self.stage(Stage::Body, given)).map_or_default(|plans| plans.into_iter().collect())
    }

    /// Holds module `m`'s `entry`, and the row of length `row` that the run made
    /// of it ([`Self::hold_check`]).
    pub(crate) fn hold_entry(&self, m: usize, entry: Arc<[u8]>, row: Option<usize>) -> Vec<u8> {
        self.keep_input(m, |e| &mut e.check, || Arc::clone(&entry));
        let sections = entry_sections(&entry).unwrap_or_default();
        self.hold_check(m, sections, Some(entry), row)
    }

    /// Holds what the check of module `m` gave, and reads its diagnostics and
    /// its meta section. What the loop needs of it: what the check found, the
    /// length of the `row` that the run holds of it now, if it made one
    /// (`write_held` of `selfhost/src/check/job.hd`), and the hash of what a
    /// link reads of it. Nothing when it does not read.
    fn hold_check(
        &self,
        m: usize,
        sections: Vec<CacheSection>,
        entry: Option<Arc<[u8]>>,
        row: Option<usize>,
    ) -> Vec<u8> {
        let [diags, meta, ..] = &sections[..] else {
            return Vec::new();
        };
        let mut meta = Reader::new(meta);
        let content = meta.hash();
        let mut found = meta.u8();
        self.found(Found::Check, m, diags, found & is::ERRORS != 0);
        // A module that does not parse has its parse errors besides.
        if self.clean[m].get() == Some(&false) {
            found |= is::ERRORS;
        }
        let _ = self.check[m].set(Some(CheckOut {
            entry,
            sections,
            found,
        }));
        if Reader::new(self.check_part(m, CheckOut::DEBUGS)).count() > 0 {
            self.files.found(m);
            self.any_debugs
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.table.modules[m].package == 0 {
            let starts = self.check_part(m, CheckOut::STARTS);
            if starts.iter().any(|&b| b != 0) {
                self.any_entries
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                if Reader::new(starts).u32() != 0 {
                    self.any_cases
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        let mut held = Writer::default();
        held.u8(found);
        held.u8(u8::from(row.is_some()));
        held.u32(u32_of(row.unwrap_or(0)));
        held.hash(content);
        held.bytes
    }

    /// Holds module `m`'s row of its stored entry's `sections` in a check run,
    /// which collects no program: a module whose key matches a row needs no
    /// entry. The length of the row, and its sections.
    fn record_row(
        &self,
        m: usize,
        sections: &[CacheSection],
    ) -> Option<(usize, Vec<CacheSection>)> {
        (self.analyze())
            .then(|| self.rows.make_check(m, sections))
            .flatten()
    }

    #[inline(never)]
    /// Reports what the front half found. Whether the run goes on to build a
    /// program.
    pub(crate) fn package_result(&self) -> bool {
        if self.metadata_only {
            return false;
        }
        self.report_found();
        self.settle_unsupported();
        self.settle_poison();
        match &self.goal {
            Goal::Program { .. }
            | Goal::ReplInput { .. }
            | Goal::Tests { .. }
            | Goal::Scenario { .. }
            | Goal::Fixture { .. }
            | Goal::Engine => {
                // A run with a query (`hd lsp`, the REPL's completion)
                // answers it from the checks and builds no program.
                !lock(&self.diags).has_errors() && self.query.is_none()
            }
            Goal::Analyze | Goal::CheckTests => false,
        }
    }
}

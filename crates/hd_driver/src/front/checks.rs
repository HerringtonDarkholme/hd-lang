//! The checks of a module: its key, its bodies, its `check` entry, and the
//! package's result over all of them.

use hd_base::work::{Counter, add};
use hd_base::{FileId, Span};

use super::{
    Arc, CheckInput, CheckOut, CheckOutput, EntryKind, Found, Goal, Hash128, Item, ModuleId,
    NotImplemented, OwnerMap, Plans, Reader, Run, Stage, UnitId, UnitImpls, UnitJob, Writer, is,
    join_sections, lock, u32_of, unit_stage,
};
use crate::Owed;
use crate::unit_stage::UnitGoal;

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
                return Some(self.read_check(m, &sections, CheckInput::Fetched));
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
        self.read_check(m, &sections, CheckInput::Row)
    }

    /// Takes what a check gave of module `m`, `given` (`Given.written` of
    /// `selfhost/src/check/kept.hd`), and stores its entry under `key`.
    fn keep_check(&self, m: usize, key: Option<Hash128>, given: &[u8]) -> Vec<u8> {
        let mut r = Reader::new(given);
        let sections: Vec<&[u8]> = (0..r.count()).map(|_| r.blob()).collect();
        add(Counter::StageBodies, u64::from(r.u32()));
        let whole = (r.u8() != 0).then(|| (r.blob(), r.blob()));
        if self.renders_module(m) {
            self.note_tir(&sections, whole);
        }
        if let Some(key) = key {
            self.put(EntryKind::Check, key, &sections);
        }
        lock(&self.counters)
            .modules_checked
            .push(self.table.modules[m].path.clone());
        let input = if key.is_some() {
            CheckInput::Fresh
        } else {
            CheckInput::Full
        };
        self.read_check(m, &sections, input)
    }

    /// The answer to `lines M`: the length of the file of the module at the
    /// place `m`, and where its code lines start.
    pub(super) fn code_lines(&self, m: &str) -> Vec<u8> {
        let mut w = Writer::default();
        if let Some(m) = m.parse().ok().filter(|m| *m < self.skim.len()) {
            let skim = &self.skim_of(m).file;
            let (starts, len) = (&skim.code_lines, skim.len);
            w.u32(len);
            w.len_of(starts);
            for at in starts {
                w.u32(*at);
            }
        }
        w.bytes
    }

    /// Which unit declares what: every module's path node.
    pub(crate) fn owners(&self) -> &OwnerMap {
        self.owners.get_or_init(|| {
            let names = self.names();
            let mut o = OwnerMap::default();
            for m in &self.table.modules {
                o.insert(names.module(&m.path), m.unit);
            }
            o
        })
    }

    /// A unit's impls, frozen with its interface (`docs/compiler/type-checking.md` (trait solver) §3.2,
    /// §3.3); `None` when the interface was not built.
    pub(crate) fn unit_impls(&self, f: UnitId) -> Option<&UnitImpls> {
        self.unit_impls[f.idx()]
            .get_or_init(|| {
                let iface = self.iface_of(f)?;
                // Only the impls' records are read (#213).
                let impls: Vec<&Item> = iface.items.impls().collect();
                let table = hd_iface::impl_table(&self.names(), &impls);
                let fi = UnitImpls::new(f, table, self.pool.types(), &self.paths, self.owners());
                lock(&self.counters).view_units += 1;
                Some(Arc::new(fi))
            })
            .as_deref()
    }

    /// The member steps of the templates that module `m` declares
    /// (`docs/compiler/type-checking.md` (trait solver) §3.9), which one job of the
    /// front stage checks, over what the module's unit uses. No step depends
    /// on another template's plan. One whose body has an error, which its
    /// module reports, has no plan.
    pub(crate) fn template_plans(&self, m: usize) -> Plans {
        let module = &self.table.modules[m];
        let fi = module.unit.idx();
        let only = [ModuleId::from_raw(u32_of(m))];
        let job = unit_stage::job(UnitGoal::Plans, fi, &only, false);
        let given =
            self.serving(|instance, serve| instance.plans(&self.names(), &module.path, job, serve));
        (self.stage(Stage::Body, given)).map_or_default(|plans| plans.into_iter().collect())
    }

    /// Reads diagnostics and the meta section; the rest waits for `Collect`.
    /// What the loop needs of it: what the check found, and the length of the
    /// row that the run holds of it now, if it made one (`write_held` of
    /// `selfhost/src/check/job.hd`). Nothing when it does not read.
    pub(crate) fn read_check(
        &self,
        m: usize,
        sections: &[impl AsRef<[u8]>],
        input: CheckInput,
    ) -> Vec<u8> {
        self.keep_input(
            m,
            |e| &mut e.check,
            || {
                sections
                    .iter()
                    .map(|section| section.as_ref().to_vec())
                    .collect()
            },
        );
        let (Some(d), Some(meta)) = (sections.first(), sections.get(1)) else {
            return Vec::new();
        };
        let mut meta_reader = Reader::new(meta.as_ref());
        let content = meta_reader.hash();
        let mut found = meta_reader.u8();
        self.found(Found::Check, m, d.as_ref(), found & is::ERRORS != 0);
        // A module that does not parse has its parse errors besides.
        if self.clean[m].get() == Some(&false) {
            found |= is::ERRORS;
        }
        let starts = sections.get(4).map_or(&[][..], AsRef::as_ref);
        let _ = self.starts[m].set(starts.into());
        let dbg = sections.get(6).map_or(&[][..], AsRef::as_ref);
        if Reader::new(dbg).count() > 0 {
            self.files.found(m);
        }
        let _ = self.dbg_refs[m].set(dbg.into());
        if let Some(b) = sections.get(10) {
            let _ = self.input_bindings[m].set(b.as_ref().to_vec());
        }
        // Like rustc's should_codegen, gate the work on the requested output.
        // Fresh bodies recorded closure origins during checking. A fetched
        // entry still supplies those locations to other modules' diagnostics.
        // Cost: skip joining and retaining all section bytes for a fresh row.
        let (retain, row) = match input {
            CheckInput::Row => (false, None),
            CheckInput::Full => (true, None),
            CheckInput::Fresh | CheckInput::Fetched => {
                let row = self.record_row(m, sections);
                let retain = row.is_none()
                    || matches!(input, CheckInput::Fetched)
                    || self.check_output == CheckOutput::DiagnosticsAndPositions;
                (retain, row)
            }
        };
        let _ = self.check[m].set(Some(CheckOut {
            entry: retain.then(|| Arc::from(join_sections(sections))),
            flow: sections.get(5).map_or(&[][..], AsRef::as_ref).into(),
            c_tables: sections.get(9).map_or(&[][..], AsRef::as_ref).into(),
            content,
            found,
            joint: sections.get(8).map_or(&[][..], AsRef::as_ref).into(),
        }));
        let mut held = Writer::default();
        held.u8(found);
        held.u8(u8::from(row.is_some()));
        held.u32(u32_of(row.unwrap_or(0)));
        held.bytes
    }

    /// Holds module `m`'s row of its stored entry's `sections` in a check run,
    /// which collects no program: a module whose key matches a row needs no
    /// entry. The length of the row.
    fn record_row(&self, m: usize, sections: &[impl AsRef<[u8]>]) -> Option<usize> {
        (self.analyze()).then(|| self.rows.make_check(m, sections))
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

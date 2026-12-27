//! The front half of a run: its parses, and what a unit reaches. `graph`
//! follows the loop that says what to do next; `interfaces`, `checks` and
//! `order` hold the tasks of a unit, of a module and of the package; `entries`
//! holds the stored forms.

mod about;
mod checks;
mod entries;
pub(crate) mod graph;
mod interfaces;
mod reported;
mod together;

use super::{
    Arc, BuildProfile, CacheSection, CacheStore, CheckInput, CheckOut, CheckOutput, CheckedModule,
    EntryKind, ExtTask, FileId, Goal, Hash128, HashMap, HashSet, InitRun, InputEntries, Item,
    ModuleId, Mutex, Names, NotImplemented, OnceLock, OwnerMap, Plans, Reader, ReplInputs,
    ReusedIface, Run, SkimOut, Span, Spawn, Stage, TaskId, TaskKind, UnitId, UnitIface, UnitImpls,
    UnitJob, Writer, lock, parse_key, rows, selfhost, skims, u32_of, unit_stage,
};
pub(crate) use entries::*;
pub(crate) use graph::HeldIface;
pub(crate) use reported::{Found, Unplaced};
pub(crate) use together::{Judged, is};

impl Run<'_> {
    pub(crate) fn skim_of(&self, m: usize) -> &SkimOut {
        &self.skim[m]
    }

    /// Whether module `m`'s file parses. The first ask parses it, unless its
    /// skim or a unit's job did (#2625), and reports what is wrong.
    fn parsed(&self, m: usize) -> bool {
        *self.parse[m].get_or_init(|| {
            let path = &self.table.sources[m].1;
            let found = self.files.file(m, &self.texts[m], path);
            let file = FileId::from_raw(u32_of(m));
            lock(&self.counters)
                .parsed
                .push(self.table.modules[m].path.clone());
            let found = match found {
                Ok(found) => found,
                Err(stop) => {
                    // The stage's bug: reported once, here, at the file; the
                    // file reads as holding nothing.
                    let stop = stop.at(Span { file, lo: 0, hi: 0 });
                    self.report_lock().not_implemented(Stage::Parse, &stop.what);
                    self.stop(Stage::Parse, &stop);
                    return false;
                }
            };
            *(lock(&self.counters).tasks.entry("Parse")).or_default() += 1;
            let Some(first) = found.diagnostics.first() else {
                self.report_lock().ok(Stage::Parse);
                return true;
            };
            let what = format!("full parser reports {}", first.code.as_str());
            self.report_lock().not_implemented(Stage::Parse, &what);
            let here = |at: Span| Span { file, ..at };
            let mut d = lock(&self.diags);
            for x in &found.diagnostics {
                d.push(x.code, x.severity, here(x.primary), &x.message);
                for fix in &x.fixes {
                    let edits = fix.edits.iter();
                    let edits: Vec<_> = edits.map(|(at, text)| (here(*at), &**text)).collect();
                    d.add_fix(&fix.message, fix.safety, &edits);
                }
            }
            false
        })
    }

    /// The full paths of a fixture's modules, made once per run, as each
    /// module of the package asks for its own; none for another goal.
    pub(crate) fn fixture_modules(&self) -> &HashSet<String> {
        self.fixture_modules.get_or_init(|| {
            let Goal::Fixture { modules } = &self.goal else {
                return HashSet::default();
            };
            let package = hd_project::package_ident(&self.package);
            modules.iter().map(|m| format!("{package}.{m}")).collect()
        })
    }
}

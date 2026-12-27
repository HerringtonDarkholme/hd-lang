//! The front half of a run: its interfaces and its checks. `board` has the
//! threads and the jobs that hd's loop hands out, `graph` does what the loop
//! says beside them, `interfaces` and `checks` answer the jobs and hold what they
//! made; `entries` holds the stored forms.

mod about;
mod board;
mod checks;
mod entries;
pub(crate) mod graph;
mod interfaces;
mod reported;
mod together;

use super::{
    Arc, BuildProfile, CacheSection, CheckInput, CheckOut, CheckOutput, EntryKind, Goal, Hash128,
    HashSet, InitRun, InputEntries, Item, ModuleId, Mutex, Names, NotImplemented, OnceLock,
    OwnerMap, Plans, Reader, ReplInputs, ReusedIface, Run, SkimOut, Stage, UnitId, UnitIface,
    UnitImpls, UnitJob, Writer, lock, rows, selfhost, skims, u32_of, unit_stage,
};
pub(crate) use entries::*;
pub(crate) use graph::HeldIface;
pub(crate) use reported::{Found, Unplaced};
pub(crate) use together::is;

impl Run<'_> {
    pub(crate) fn skim_of(&self, m: usize) -> &SkimOut {
        &self.skim[m]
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

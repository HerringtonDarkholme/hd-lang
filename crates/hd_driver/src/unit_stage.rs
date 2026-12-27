//! The driver's side of the questions about one unit that it asks the front
//! stage (`crates/hd_iface/DESIGN.md` §4.13), and what the stage reads of an
//! interface. A job names a unit and its modules by their places in the project
//! (`Run::project`). The interfaces and the parses that it reads follow on
//! demand, since a unit reads a few of the interfaces its closure holds; rustc's
//! query calls are such a boundary too.

use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, ModuleId};
use hd_iface::iface::Names;
use hd_types::impls::{MemberOn, MemberStep};
use hd_types::wire::Tables;

use crate::front::graph::HeldIface;

/// What the driver asks the stage for ([`job`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitGoal {
    /// What the templates that tuples and unions derive with, those of the
    /// only module the job names, ask of each member ([`plans`]).
    Plans,
    /// The names that the scope of the only module the job names binds
    /// (`scope_names` of `selfhost/src/front.hd`).
    Scope,
}

impl UnitGoal {
    fn word(self) -> &'static str {
        match self {
            UnitGoal::Plans => "plans",
            UnitGoal::Scope => "scope",
        }
    }
}

/// The name a stage holds a file's parse under for one run: its text's
/// hash, since a parse is a function of the text alone, so two modules of
/// one text have one parse.
pub(crate) fn file_key(source: Hash128) -> String {
    format!("{:032x}", source.0)
}

/// The job for `goal` of the modules `modules` of unit `unit`, with their
/// `tests:` blocks when `tested` (`read_line` of
/// `selfhost/src/resolve/job.hd`).
pub(crate) fn job(goal: UnitGoal, unit: usize, modules: &[ModuleId], tested: bool) -> Vec<u8> {
    let mut line = format!("goal {} {unit} {}", goal.word(), u8::from(tested));
    for m in modules {
        let _ = write!(line, " {}", m.idx());
    }
    line.into_bytes()
}

/// What the stage reads of the unit's dependency `iface`: the item blob,
/// the names no export gives, the unit's modules and its deep hash.
/// cost: O(the blob), copied once here and once into the stage.
pub(crate) fn dependency(iface: &HeldIface, modules: &[&str]) -> Vec<u8> {
    let [blob, _, _, private, looped, uses, ..] = &iface.sections[..] else {
        // ruled out: an interface is held with every section.
        return Vec::new();
    };
    let mut w = Writer::default();
    w.blob(blob);
    for rows in [&**private, &**looped, &*iface.broken, &**uses] {
        w.bytes.extend_from_slice(rows);
    }
    w.len_of(modules);
    for m in modules {
        w.str(m);
    }
    w.hash(iface.deep);
    w.bytes
}

/// A template with its member steps.
pub(crate) type TemplatePlan = (DefId, Arc<[MemberStep]>);

/// The member steps of each template of a module whose plan is known
/// (`encode_plans` of `selfhost/src/check/plans.hd`), or `None` when they do
/// not read.
pub(crate) fn plans(names: &Names<'_>, bytes: &[u8]) -> Option<Vec<TemplatePlan>> {
    let mut r = Reader::new(bytes);
    let tables = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    let mut out = Vec::new();
    for _ in 0..r.count() {
        let template = tables.def(r.u32())?;
        let steps = (0..r.count()).map(|_| {
            Some(MemberStep {
                on: match r.u8() {
                    0 => MemberOn::Elements,
                    1 => MemberOn::RestItem,
                    2 => MemberOn::RestList,
                    _ => return None,
                },
                trait_: tables.def(r.u32())?,
                args: tables.list(r.u32())?,
            })
        });
        out.push((template, steps.collect::<Option<Arc<[_]>>>()?));
    }
    (r.ok() && r.at_end()).then_some(out)
}

//! The driver's side of the front stage (#3389, #3384,
//! `crates/hd_iface/DESIGN.md` §4.13): the unit it gives, its answers to
//! what the stage asks, and the interface entry it takes back.
//!
//! A job names a unit and its modules by their places in the project
//! (`Run::project`). The interfaces and the parses that it reads follow on
//! demand, since a unit reads a few of the interfaces its closure holds;
//! rustc's query calls are such a boundary too. What comes back is the entry the store keeps
//! per unit (`Run::unit_iface`), so the driver reads it as it reads a
//! stored one.

use std::fmt::Write as _;
use std::sync::Arc;

use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, Hash128, ModuleId};
use hd_iface::iface::{ImportIndex, Names};
use hd_types::impls::{MemberOn, MemberStep};
use hd_types::wire::Tables;

use hd_stages::UnitColumns as Columns;

use crate::front::graph::{HeldIface, SECTIONS};

/// What the driver asks the stage for ([`job`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitGoal {
    /// The unit's interface entry ([`UnitEntry`]).
    Entry,
    /// What the unit's uses report, for an interface this run reused
    /// (`use_diags` in `selfhost/src/resolve/resolver.hd`): the last column alone.
    Uses,
    /// The unit's function bodies, for the check stage ([`bodies`]): the
    /// first column alone.
    Bodies,
    /// What the templates that tuples and unions derive with, those of the
    /// only module the job names, ask of each member ([`plans`]): the
    /// first column alone.
    Plans,
    /// The names that the scope of the only module the job names binds
    /// (`scope_names` of `selfhost/src/front.hd`): the first column alone.
    Scope,
    /// Which use paths name no root or no module, for a unit the run
    /// builds no interface of: the last column of [`UnitEntry`] alone.
    Paths,
}

impl UnitGoal {
    pub(crate) fn word(self) -> &'static str {
        match self {
            UnitGoal::Entry => "entry",
            UnitGoal::Uses => "uses",
            UnitGoal::Bodies => "bodies",
            UnitGoal::Plans => "plans",
            UnitGoal::Scope => "scope",
            UnitGoal::Paths => "paths",
        }
    }
}

/// The interface entry a resolve stage gave: the read list, the entry's
/// sections in the order of its row, and what the row leaves out.
#[derive(Clone, Debug, Default)]
pub struct UnitEntry {
    /// The questions the build asked of the run's modules, and which
    /// interfaces it opened, a list that the loop keys the row by.
    pub reads: Vec<u8>,
    /// The sections of a stored entry, in its order ([`SECTIONS`]).
    pub sections: [Vec<u8>; SECTIONS],
    /// The names of declarations that do not parse, which only an interface
    /// built this run holds.
    pub broken: Vec<u8>,
    /// What the uses report, encoded as the diagnostics section is.
    pub use_diags: Vec<u8>,
}

impl UnitEntry {
    /// The entry of every column of the goal.
    pub fn of(mut columns: Columns) -> Result<UnitEntry, String> {
        let mut take = |k: usize| {
            (columns[k].take()).ok_or_else(|| format!("the stage gave no column {}", k + 1))
        };
        Ok(UnitEntry {
            reads: take(0)?,
            sections: [
                take(1)?,
                take(2)?,
                take(3)?,
                take(4)?,
                take(5)?,
                take(6)?,
                take(7)?,
                take(8)?,
            ],
            broken: take(11)?,
            use_diags: take(12)?,
        })
    }

    pub(crate) fn digest(&self) -> &[u8] {
        &self.sections[SECTIONS - 1]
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

/// Std's public exports of `name` and its modules of that name, a row a
/// line: `home NAME MODULE DECLARED REEXPORT` and `leaf NAME MODULE`.
pub(crate) fn hint_rows(index: &ImportIndex, name: &str) -> String {
    let mut out = String::new();
    let (homes, modules) = index.candidates(name);
    for (module, declared, reexport) in homes {
        let reexport = u8::from(*reexport);
        let _ = writeln!(out, "home {name} {module} {declared} {reexport}");
    }
    for module in modules {
        let _ = writeln!(out, "leaf {name} {module}");
    }
    out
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

/// What a check stage gave of a module (`write_module` of
/// `selfhost/src/check/kept.hd`, which says what each part is).
#[derive(Debug, Default)]
pub(crate) struct CheckedModule {
    /// The sections of its `check` entry.
    pub sections: Vec<Vec<u8>>,
    pub has_errors: bool,
    pub open: Vec<Open>,
    /// Which invariant of the checker the module breaks.
    pub broken: Option<String>,
    /// The path of a body that stands for an error that the module has not.
    pub poisoned: Option<String>,
    /// How many bodies its check finished.
    pub bodies: u32,
    /// For a module with an error, the sections of its bodies and of their
    /// frames as they are with the bodies, when the job asks for them.
    pub whole: Option<[Vec<u8>; 2]>,
    /// What the linter finds in it, when the job asks: rows as those of
    /// section 0.
    pub findings: Option<Vec<u8>>,
    /// What it gives an editor, when its job asks (`selfhost/src/ide`): bytes
    /// that only the front stage reads.
    pub told: Option<Vec<u8>>,
}

/// A question that the checker left open, a bug of it.
#[derive(Debug)]
pub(crate) struct Open {
    /// Where, in the module's file.
    pub at: (u32, u32),
    /// The path of the body or the module that it is of.
    pub of: String,
    pub why: String,
}

/// What a check stage gave of its job's `count` modules. `None` when it does
/// not read. Cost: one copy of each part.
pub(crate) fn bodies(bytes: &[u8], count: usize) -> Option<Vec<CheckedModule>> {
    let mut r = Reader::new(bytes);
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let module = CheckedModule {
            sections: (0..r.count()).map(|_| r.blob().to_vec()).collect(),
            has_errors: r.u8() == 1,
            open: (0..r.count())
                .map(|_| Open {
                    at: (r.u32(), r.u32()),
                    of: r.str().to_owned(),
                    why: r.str().to_owned(),
                })
                .collect(),
            broken: some(r.str()),
            poisoned: some(r.str()),
            bodies: r.u32(),
            whole: (r.u8() == 1).then(|| [r.blob().to_vec(), r.blob().to_vec()]),
            findings: (r.u8() == 1).then(|| r.blob().to_vec()),
            told: (r.u8() == 1).then(|| r.blob().to_vec()),
        };
        out.push(module);
    }
    (r.ok() && r.at_end()).then_some(out)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checked_module_reads_whole_or_not_at_all() {
        let mut w = Writer::default();
        w.u32(2);
        w.blob(b"rows");
        w.blob(b"meta");
        w.u8(1);
        w.u32(1);
        w.u32(3);
        w.u32(4);
        w.str("app/f");
        w.str("a form");
        w.str("");
        w.str("app/g");
        w.u32(7);
        w.u8(1);
        w.blob(b"bodies");
        w.blob(b"frames");
        let plain = [&*w.bytes, &[0, 0]].concat();
        let given = bodies(&plain, 1).unwrap().remove(0);
        assert_eq!(given.sections, [b"rows".to_vec(), b"meta".to_vec()]);
        assert!(given.has_errors && given.broken.is_none() && given.findings.is_none());
        assert_eq!((given.open[0].at, &*given.open[0].why), ((3, 4), "a form"));
        assert_eq!(
            (given.poisoned.as_deref(), given.bodies),
            (Some("app/g"), 7)
        );
        assert_eq!(given.whole.unwrap()[1], b"frames");
        assert_eq!(bodies(&[&*plain, &*plain].concat(), 2).unwrap().len(), 2);
        w.u8(1);
        w.blob(b"found");
        w.u8(0);
        let given = bodies(&w.bytes, 1).unwrap();
        assert_eq!(given[0].findings.as_deref(), Some(&b"found"[..]));
        assert!(given[0].told.is_none());
        assert!(bodies(&plain, 2).is_none());
        assert!(bodies(&plain[..plain.len() - 1], 1).is_none());
        assert!(bodies(&[&*plain, b"x"].concat(), 1).is_none());
    }

    #[test]
    fn an_entry_takes_every_column() {
        let mut columns: Columns = std::array::from_fn(|k| Some(vec![u8::try_from(k).unwrap()]));
        let entry = UnitEntry::of(columns.clone()).unwrap();
        assert_eq!((entry.reads[0], entry.digest()[0]), (0, 8));
        assert_eq!((entry.broken[0], entry.use_diags[0]), (11, 12));
        columns[4] = None;
        assert_eq!(
            UnitEntry::of(columns).unwrap_err(),
            "the stage gave no column 5"
        );
    }
}

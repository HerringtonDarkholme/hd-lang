//! The driver's side of the front stage (#3389, #3384,
//! `crates/hd_iface/DESIGN.md` §4.13): the unit it gives, its answers to
//! what the stage asks, and the interface entry it takes back.
//!
//! A unit crosses as a bundle, the form the equivalence harness writes to
//! disk (`resolve_trace`), so the stage reads one format; in the compiler
//! a module's line names its parse, which the stage holds. The answers
//! follow on demand, one per module or unit asked about, since a unit
//! reads a few of the interfaces its closure holds; rustc's query calls
//! are such a boundary too. What comes back is the entry the store keeps
//! per unit (`Run::unit_iface`), so the driver reads it as it reads a
//! stored one.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::check::comparison::SourceFacts;
use hd_base::wire::{Reader, Writer};
use hd_base::{DefId, FileId, HashMap, ModuleId};
use hd_iface::UnitIface;
use hd_iface::iface::{ImportIndex, Names};
use hd_project::UseRoots;
use hd_types::impls::{MemberOn, MemberStep};
use hd_types::wire::Tables;

use hd_stages::UnitColumns as Columns;

/// What the driver asks the stage for, the first line of its bundle.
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
    /// only module the bundle names, ask of each member ([`plans`]): the
    /// first column alone.
    Plans,
    /// One module of the unit, the only one the bundle names, as the
    /// checks read it (`Run::lower_module`): five columns, its items, their
    /// documentation, its facts (`hd_iface::module_wire`), and what its
    /// uses and its `tests:` block report.
    Module,
    /// Which use paths name no root or no module, for a unit the run
    /// builds no interface of: the last column of [`UnitEntry`] alone.
    Paths,
    /// Std's import index (`selfhost/src/resolve/std_names.hd`), of the
    /// unit of all std's modules: the last column alone. Any other job may
    /// give that column too, when a hint made the stage build the index.
    Hints,
}

impl UnitGoal {
    pub(crate) fn word(self) -> &'static str {
        match self {
            UnitGoal::Entry => "entry",
            UnitGoal::Uses => "uses",
            UnitGoal::Bodies => "bodies",
            UnitGoal::Plans => "plans",
            UnitGoal::Module => "module",
            UnitGoal::Hints => "hints",
            UnitGoal::Paths => "paths",
        }
    }
}

/// The interface entry a resolve stage gave: the read list, the entry's
/// sections in the store's order, and what the entry leaves out.
#[derive(Clone, Debug, Default)]
pub struct UnitEntry {
    /// The read list (`encode_reads`).
    pub reads: Vec<u8>,
    /// The ten sections of a stored entry, in its order.
    pub sections: [Vec<u8>; 10],
    /// The names of declarations that do not parse, which only an
    /// interface built this run holds (`encode_private_names`).
    pub broken: Vec<u8>,
    /// What the uses report, encoded as the
    /// diagnostics section is.
    pub use_diags: Vec<u8>,
}

impl UnitEntry {
    /// The entry of every column.
    pub fn of(columns: Columns) -> Result<UnitEntry, String> {
        if let Some(k) = columns.iter().position(Option::is_none) {
            return Err(format!("the stage gave no column {}", k + 1));
        }
        let [
            reads,
            items,
            diags,
            anchors,
            private,
            loops,
            uses,
            hidden,
            mentions,
            docs,
            transitive,
            broken,
            use_diags,
        ] = columns.map(Option::unwrap_or_default);
        Ok(UnitEntry {
            reads,
            sections: [
                items, diags, anchors, private, loops, uses, hidden, mentions, docs, transitive,
            ],
            broken,
            use_diags,
        })
    }
}

/// A module of a unit, as a bundle gives it to the stage.
pub(crate) struct ModLines<'a> {
    pub path: &'a str,
    pub tests: bool,
    pub roots: &'a UseRoots,
    /// For a REPL input: the modules its session is made of, in the order
    /// they nest.
    pub session: Option<&'a [Nested]>,
    pub source: Source<'a>,
    pub entering: &'a Entering,
    /// What a job for bodies asks of the module.
    pub check: Option<&'a Checking>,
}

/// What of a module depends on the program that a run starts, which only
/// the driver knows.
#[derive(Debug, Default)]
pub(crate) struct Entering {
    /// Whether its top level runs as entry behavior in this run
    /// (`Run::runs_entry_behavior`).
    pub runs: bool,
    /// Whether its public `main` is an entry point (`Run::entry_module`).
    pub module: bool,
    /// Its path as its declarations print, when that is another
    /// (`Run::printed_module`).
    pub prints: Option<String>,
    /// Its file, as a call site's record names it (`fn.caller.record`).
    pub file: String,
}

/// A module whose top-level names a REPL input sees.
pub(crate) struct Nested {
    /// What declares them: `src/lib.hd`, or `repl#N`.
    pub by: String,
    pub module: String,
    pub unit: String,
}

/// A module's text in a bundle.
pub(crate) enum Source<'a> {
    /// The text itself, for a bundle on disk.
    Text(&'a str),
    /// Its key ([`file_key`]): the stage holds its parse, or asks for the
    /// text once (`source PATH`). For a module a query asked about, an
    /// item whose parse errors left its tree whole is an item
    /// (`Run::parse_of`).
    Key { key: &'a str, asked: bool },
}

/// The name a stage holds a file's parse under for one run: its text's
/// hash, since a parse is a function of the text alone, so two modules of
/// one text have one parse.
/// `HD_WORK`'s `stage_key_bytes` counts the bytes hashed.
pub(crate) fn file_key(text: &str) -> String {
    hd_base::work::add(hd_base::work::Counter::StageKeyBytes, text.len() as u64);
    format!("{:032x}", hd_base::hash128(text.as_bytes()).0)
}

/// The modules of the unit at `path` as a bundle's lines: each module's
/// source or its key, use roots and, for a REPL input, session. The
/// caller ends the unit with its answers, if any, and `end`.
pub(crate) fn bundle<'a>(path: &str, mods: impl IntoIterator<Item = ModLines<'a>>) -> Vec<u8> {
    let mut bundle = Vec::new();
    let mut head = format!("unit {path}\n");
    for m in mods {
        let tests = u8::from(m.tests);
        match m.source {
            Source::Key { key, asked } => {
                let asked = u8::from(asked);
                let _ = writeln!(head, "file {} {tests} {key} {asked}", m.path);
            }
            Source::Text(text) => {
                let _ = writeln!(head, "module {} {tests} {}", m.path, text.len());
                bundle.extend_from_slice(head.as_bytes());
                bundle.extend_from_slice(text.as_bytes());
                head.clear();
                head.push('\n');
            }
        }
        let Entering {
            runs,
            module,
            prints,
            file,
        } = m.entering;
        if *runs || *module {
            let _ = writeln!(head, "entry {} {}", u8::from(*runs), u8::from(*module));
        }
        if let Some(prints) = prints {
            let _ = writeln!(head, "prints {prints}");
        }
        if !file.is_empty() {
            let _ = writeln!(head, "at {file}");
        }
        if let Some(check) = m.check {
            match check.notes {
                Notes::None => {}
                Notes::Lints => head.push_str("facts 0\n"),
                Notes::Names => head.push_str("facts 1\nnames\n"),
                Notes::Completion { offset } => {
                    let _ = writeln!(head, "facts 1\ncomplete {offset}");
                }
            }
            for (module, name) in &check.binds {
                let _ = writeln!(head, "binds {module} {name}");
            }
            for (asked, line) in [
                (check.verify, "verify\n"),
                (check.whole, "whole\n"),
                (check.lasting, "lasting\n"),
            ] {
                if asked {
                    head.push_str(line);
                }
            }
        }
        roots(m.roots, &mut head);
        if let Some(outer) = m.session {
            nest_rows(outer, &mut head);
        }
    }
    bundle.extend_from_slice(head.as_bytes());
    bundle
}

/// The host capability traits of the run's profile, a `host MODULE NAME` row
/// each, which a unit with an entry module takes
/// (`module.profile.definition`).
pub(crate) fn host_rows(names: &Names<'_>, profile: &[DefId]) -> String {
    let mut out = String::new();
    for &def in profile {
        let _ = writeln!(
            out,
            "host {} {}",
            names.module_of(def),
            names.display_name(def)
        );
    }
    out
}

/// What a unit's job says of the hosts of the traits that its modules `mods`
/// declare (`selfhost/src/check/boundary.hd`): a `bounds MODULE NAME` row for
/// each host capability trait of the run's profile among them, and only when
/// there is one a `provides MODULE NAME LIBRARY` row for each trait of a
/// package's `[host]` table, `-` for one that no C library provides.
pub(crate) struct BoundRows {
    /// The first rows, by the module that declares the traits.
    by_module: HashMap<ModuleId, String>,
    provided: String,
}

impl BoundRows {
    /// The rows of the profile's traits `bound`, each a module and a name,
    /// and of the packages' traits `provided`, each its path and its library.
    pub(crate) fn new<'a>(
        module: impl Fn(&str) -> Option<ModuleId>,
        bound: impl Iterator<Item = &'a str>,
        provided: impl Iterator<Item = (String, Option<&'a str>)>,
    ) -> Self {
        let mut by_module = HashMap::<ModuleId, String>::default();
        for path in bound {
            if let Some((at, name)) = path.rsplit_once('.')
                && let Some(m) = module(at)
            {
                let _ = writeln!(by_module.entry(m).or_default(), "bounds {at} {name}");
            }
        }
        let mut rows = String::new();
        for (path, library) in provided {
            if let Some((at, name)) = path.rsplit_once('.') {
                let library = library.unwrap_or("-");
                let _ = writeln!(rows, "provides {at} {name} {library}");
            }
        }
        Self {
            by_module,
            provided: rows,
        }
    }

    /// The rows of a job of the modules `mods`.
    pub(crate) fn of(&self, mods: impl Iterator<Item = ModuleId>) -> String {
        let mut out: String = mods
            .filter_map(|m| self.by_module.get(&m).map(String::as_str))
            .collect();
        if !out.is_empty() {
            out.push_str(&self.provided);
        }
        out
    }
}

/// What the roots of a module's use paths name: a `roots` row, then a
/// `dep` or `dev` row per dependency.
fn roots(r: &UseRoots, out: &mut String) {
    let access = match r.access {
        hd_project::DevAccess::None => "none",
        hd_project::DevAccess::Unit => "unit",
        hd_project::DevAccess::All => "all",
    };
    let _ = writeln!(
        out,
        "roots {} {} {} {access} {}",
        r.pkg,
        r.base,
        r.floor,
        u8::from(r.doc_test)
    );
    for (name, root) in &r.deps {
        let _ = writeln!(out, "dep {name} {root}");
    }
    for (name, root, cyclic) in &r.dev {
        let _ = writeln!(out, "dev {name} {root} {}", u8::from(*cyclic));
    }
}

/// The session a REPL input's scope is nested in: `session` and its
/// modules, then a `nest BY MODULE UNIT` row for each.
fn nest_rows(outer: &[Nested], out: &mut String) {
    out.push_str("session");
    for n in outer {
        let _ = write!(out, " {}", n.module);
    }
    out.push('\n');
    for Nested { by, module, unit } in outer {
        let _ = writeln!(out, "nest {by} {module} {unit}");
    }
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
pub(crate) fn dependency(names: &Names<'_>, iface: &UnitIface, modules: &[&str]) -> Vec<u8> {
    let mut w = Writer::default();
    w.blob(&iface.blob);
    for rows in [&iface.private_names, &iface.loop_names, &iface.broken_names] {
        let rows: Vec<_> = rows.iter().cloned().collect();
        w.bytes.extend(hd_iface::encode_private_names(names, &rows));
    }
    w.bytes
        .extend(hd_iface::encode_module_uses(&iface.module_uses));
    w.len_of(modules);
    for m in modules {
        w.str(m);
    }
    w.hash(iface.deep_hash);
    w.bytes
}

/// The facts of a module that a [`UnitGoal::Bodies`] job asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notes {
    None,
    /// Those that a lint reads, of its bodies without errors.
    Lints,
    /// Those of every body, and the map of the names the module writes
    /// (`selfhost/src/ide/names.hd`).
    Names,
    /// Those of every body, and what may be written at the byte `offset`
    /// (`selfhost/src/ide/complete.hd`).
    Completion {
        offset: u32,
    },
}

/// A module of a [`UnitGoal::Bodies`] job.
#[derive(Clone, Debug)]
pub(crate) struct Checking {
    pub file: FileId,
    pub notes: Notes,
    /// The capabilities that the test runner binds for its test cases, each
    /// a module and a name; none when the job does not ask for them.
    pub binds: Vec<(String, String)>,
    /// Whether the stage holds each checked body to the verifier
    /// (`pkg.tir.verify`).
    pub verify: bool,
    /// Whether the job gives the bodies of the module when it has an error
    /// too, for a view of them.
    pub whole: bool,
    /// Whether later inputs of a session see its bindings.
    pub lasting: bool,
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
    /// What the linter reads of it, when the job asks for it.
    pub facts: Option<SourceFacts>,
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

/// What a check stage gave of the modules that its job asked for as `modules`
/// say. `None` when it does not read. Cost: one copy of each part.
pub(crate) fn bodies(
    names: &Names<'_>,
    bytes: &[u8],
    modules: &[Checking],
) -> Option<Vec<CheckedModule>> {
    let mut r = Reader::new(bytes);
    let some = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    let mut out = Vec::with_capacity(modules.len());
    for m in modules {
        let mut module = CheckedModule {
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
            facts: None,
            told: None,
        };
        if m.notes != Notes::None {
            let mut facts = Reader::new(r.blob());
            let tables = Tables::read(&mut facts, names.pool, names.paths, names.syms)?;
            module.facts = Some(SourceFacts::read(&mut facts, &tables, names.syms, m.file)?);
        }
        if matches!(m.notes, Notes::Names | Notes::Completion { .. }) {
            module.told = Some(r.blob().to_vec());
        }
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
        let pool = hd_types::InternPool::new();
        let paths = hd_intern::PathTable::new();
        let syms = hd_intern::ShardedInterner::default();
        let known = hd_iface::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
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
        let one = w.bytes;
        let module = Checking {
            file: FileId::from_raw(0),
            notes: Notes::None,
            binds: Vec::new(),
            verify: false,
            whole: true,
            lasting: false,
        };
        let asked = [module.clone(), module];
        let given = bodies(&names, &one, &asked[..1]).unwrap().remove(0);
        assert_eq!(given.sections, [b"rows".to_vec(), b"meta".to_vec()]);
        assert!(given.has_errors && given.broken.is_none() && given.facts.is_none());
        assert_eq!((given.open[0].at, &*given.open[0].why), ((3, 4), "a form"));
        assert_eq!(
            (given.poisoned.as_deref(), given.bodies),
            (Some("app/g"), 7)
        );
        assert_eq!(given.whole.unwrap()[1], b"frames");
        assert_eq!(
            bodies(&names, &[&*one, &*one].concat(), &asked)
                .unwrap()
                .len(),
            2
        );
        assert!(bodies(&names, &one, &asked).is_none());
        assert!(bodies(&names, &one[..one.len() - 1], &asked[..1]).is_none());
        assert!(bodies(&names, &[&*one, b"x"].concat(), &asked[..1]).is_none());
    }

    #[test]
    fn an_entry_takes_every_column() {
        let mut columns: Columns = std::array::from_fn(|k| Some(vec![u8::try_from(k).unwrap()]));
        let entry = UnitEntry::of(columns.clone()).unwrap();
        assert_eq!((entry.reads[0], entry.sections[9][0]), (0, 10));
        assert_eq!((entry.broken[0], entry.use_diags[0]), (11, 12));
        columns[4] = None;
        assert_eq!(
            UnitEntry::of(columns).unwrap_err(),
            "the stage gave no column 5"
        );
    }
}

//! The driver's side of a ported resolve or check stage (#3389, #3384,
//! `crates/hd_resolve/DESIGN.md` §4.13): the unit it gives, its answers to
//! what the stage asks, and the interface entry it takes back.
//!
//! A unit crosses as a bundle, the form the equivalence harness writes to
//! disk (`resolve_trace`), so the stage reads one format; in the compiler
//! a module's line names its parse, which the stage holds. The answers
//! follow on demand, one per module or unit asked about, since a unit
//! reads a few of the interfaces its closure holds; rustc's query calls
//! are such a boundary too. What comes back is the entry the store keeps
//! per unit (`Run::unit_iface`), so the driver reads it as it reads a
//! stored one, and a dependent, ported or not, sees the bytes hd wrote.

use std::fmt::Write as _;

#[cfg(feature = "rust-resolve")]
use hd_base::DefId;
use hd_base::NodeIdx;
use hd_base::wire::{Reader, Writer};
use hd_check::ported::{Key, Part, Ported};
use hd_project::UseRoots;
#[cfg(feature = "rust-resolve")]
use hd_resolve::BindingKind;
use hd_resolve::UnitIface;
use hd_resolve::iface::{ImportIndex, Names};
use hd_types::wire::Tables;

/// How many columns the stage gives: those of a unit's entry, and std's
/// import index ([`UnitGoal::Hints`]).
pub const COLUMNS: usize = 14;

/// What one call of the stage gave, by column tag less one.
pub type Columns = [Option<Vec<u8>>; COLUMNS];

/// What the driver asks the stage for, the first line of its bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitGoal {
    /// The unit's interface entry ([`UnitEntry`]).
    Entry,
    /// What the unit's uses report, for an interface this run reused
    /// (`hd_resolve::use_diags`): the last column alone.
    Uses,
    /// The unit's function bodies, for the check stage ([`bodies`]): the
    /// first column alone.
    Bodies,
    /// One module of the unit, the only one the bundle names, as the
    /// checks read it (`Run::lower_module`): five columns, its items, their
    /// documentation, its facts (`hd_resolve::module_wire`), and what its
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
    /// What the uses report (`UnitOut::use_diags`), encoded as the
    /// diagnostics section is.
    pub use_diags: Vec<u8>,
}

impl UnitEntry {
    /// The entry of every column but the import index.
    pub fn of(columns: Columns) -> Result<UnitEntry, String> {
        if let Some(k) = columns[..COLUMNS - 1].iter().position(Option::is_none) {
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
            _hints,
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
    pub session: Option<Session<'a>>,
    pub source: Source<'a>,
}

/// The session of a REPL input.
pub(crate) enum Session<'a> {
    /// Its scope, for a bundle on disk.
    #[cfg(feature = "rust-resolve")]
    Bound(&'a Names<'a>, &'a hd_resolve::SessionScope),
    /// The modules the stage makes it of, in the order they nest.
    Nest(&'a [Nested]),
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
    #[cfg_attr(not(feature = "rust-resolve"), expect(dead_code))]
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
        roots(m.roots, &mut head);
        match m.session {
            #[cfg(feature = "rust-resolve")]
            Some(Session::Bound(names, session)) => session_rows(names, session, &mut head),
            Some(Session::Nest(outer)) => nest_rows(outer, &mut head),
            None => {}
        }
    }
    bundle.extend_from_slice(head.as_bytes());
    bundle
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

/// The session a REPL input's scope is nested in: `session` and its
/// modules, then a `bind NAME ORIGIN BY TARGET` row per name, where `BY` is
/// what declared it (`SessionScope::declared_by`) and the target is
/// `item MODULE NAME KIND`, `prelude MODULE NAME KIND`, `module PATH`,
/// `ambiguous` or `poison`. A scope binds only top-level items, so a
/// module and a name give one.
#[cfg(feature = "rust-resolve")]
fn session_rows(names: &Names<'_>, session: &hd_resolve::SessionScope, out: &mut String) {
    out.push_str("session");
    for m in &session.modules {
        let _ = write!(out, " {m}");
    }
    out.push('\n');
    let scope = &session.scope;
    for ((name, b), origin) in scope.name.iter().zip(&scope.binding).zip(&scope.origin) {
        let by = session.declared_by.get(name).map_or("-", String::as_str);
        let _ = write!(out, "bind {} {} {by} ", names.text(*name), *origin as u8);
        let item = |out: &mut String, word: &str| {
            let def = DefId::from_raw(b.value);
            let kind = session
                .kinds
                .get(&def)
                .map_or_else(|| "-".to_owned(), |k| (*k as u8).to_string());
            let module = names.module_text(names.module_node(def));
            let _ = writeln!(out, "{word} {module} {} {kind}", names.display_name(def));
        };
        match b.kind {
            BindingKind::Item => item(out, "item"),
            BindingKind::Prelude => item(out, "prelude"),
            BindingKind::Module => {
                let path = scope.modules.get(b.value as usize);
                let _ = writeln!(out, "module {}", path.map_or("-", String::as_str));
            }
            BindingKind::Ambiguous => out.push_str("ambiguous\n"),
            BindingKind::Poison => out.push_str("poison\n"),
        }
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
        w.bytes
            .extend(hd_resolve::encode_private_names(names, &rows));
    }
    w.bytes
        .extend(hd_resolve::encode_module_uses(&iface.module_uses));
    w.len_of(modules);
    for m in modules {
        w.str(m);
    }
    w.hash(iface.deep_hash);
    w.bytes
}

/// The bodies a check stage gave of a unit of `modules` modules: the tables
/// of their definitions' paths, then for each its module's index in the
/// unit, its key ([`Key`]), and the wire forms of its TIR and of what it has
/// beside it (`hd_types::wire::read_beside`)
/// (`selfhost/src/check/give.hd`). `None` when they do not read, or
/// when two have one key.
pub(crate) fn bodies(names: &Names<'_>, bytes: &[u8], modules: usize) -> Option<Vec<Ported>> {
    let mut out: Vec<Ported> = std::iter::repeat_with(Ported::default)
        .take(modules)
        .collect();
    let mut r = Reader::new(bytes);
    let tables = Tables::read(&mut r, names.pool, names.paths, names.syms)?;
    while !r.at_end() {
        let (module, def, part, node) = (r.u32(), r.u32(), r.u8(), r.u32());
        let (tir, beside) = (r.blob().to_vec(), r.blob().to_vec());
        if !r.ok() {
            return None;
        }
        let key = Key {
            def: tables.def(def)?,
            part: Part::from_u8(part)?,
            node: NodeIdx::from_raw(node),
        };
        if !out.get_mut(module as usize)?.add(key, tir, beside) {
            return None;
        }
    }
    Some(out)
}

/// The columns a job gave, or `None` when it gave none: the stage
/// declines the job.
pub(crate) fn given(columns: Columns) -> Option<Columns> {
    columns.iter().any(Option::is_some).then_some(columns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_has_a_table_per_module_and_a_torn_one_does_not_read() {
        let pool = hd_types::InternPool::new();
        let paths = hd_intern::PathTable::new();
        let syms = hd_intern::ShardedInterner::default();
        let known = hd_resolve::KnownItems::new(&paths);
        let names = Names {
            pool: &pool,
            paths: &paths,
            syms: &syms,
            known: &known,
        };
        let def = names.item("app", "f");
        // The bodies of `parts`, each at one node of the second module.
        let frame = |parts: &[u8]| {
            let mut t = hd_types::wire::TableWriter::new(&pool, &paths, &syms);
            let row = t.def(def);
            let mut w = Writer::default();
            t.write(&mut w);
            for &part in parts {
                w.u32(1);
                w.u32(row);
                w.u8(part);
                w.u32(7);
                w.blob(b"tir");
                w.blob(b"beside");
            }
            w.bytes
        };
        let one = frame(&[0]);
        assert_eq!(bodies(&names, &one, 2).unwrap().len(), 2);
        assert!(bodies(&names, &one, 1).is_none());
        assert!(bodies(&names, &one[..one.len() - 1], 2).is_none());
        // A definition has a body of each part, and one of each.
        assert!(bodies(&names, &frame(&[0, 7]), 2).is_some());
        assert!(bodies(&names, &frame(&[0, 0]), 2).is_none());
        assert!(bodies(&names, &frame(&[8]), 2).is_none());
    }

    #[test]
    fn a_stage_gives_every_column_or_none() {
        assert!(given(Default::default()).is_none());
        let mut columns: [Option<Vec<u8>>; COLUMNS] =
            std::array::from_fn(|k| Some(vec![u8::try_from(k).unwrap()]));
        let entry = UnitEntry::of(columns.clone()).unwrap();
        assert_eq!((entry.reads[0], entry.sections[9][0]), (0, 10));
        assert_eq!((entry.broken[0], entry.use_diags[0]), (11, 12));
        columns[4] = None;
        let columns = given(columns).unwrap();
        assert_eq!(
            UnitEntry::of(columns).unwrap_err(),
            "the stage gave no column 5"
        );
    }
}

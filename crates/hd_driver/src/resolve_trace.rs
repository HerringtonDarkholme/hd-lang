//! The resolver's inputs and views, per built unit, for the self-host
//! harness (`tests/selfhost.rs`, #3384): with
//! [`crate::Packages::resolve_trace`], a run writes down what the front
//! stage asks about each unit whose interface it builds, and prints the
//! columns that the stage gives. The unit's bundle is its modules (path,
//! use roots, source) and the answers, which is all that a program of
//! `selfhost/` reads to resolve it again.
//!
//! Bundle lines, each unit in build order:
//!
//! ```text
//! unit PATH
//! module PATH TESTS BYTES      then BYTES of source and a newline
//! roots PKG BASE FLOOR ACCESS DOC_TEST
//! dep NAME ROOT
//! dev NAME ROOT CYCLIC
//! ask unit|usable|test|published|outside|iface|rank KEY ANSWER
//! ask home NAME MODULE DECLARED REEXPORT
//! ask leaf NAME MODULE
//! end
//! ```
//!
//! An answer of `-` is none. `outside`'s answer is the rest of its line.
//! `home` and `leaf` are the std import index's rows of each name a unit
//! outside std writes ([`hd_iface::iface::ImportIndex::candidates`]).
//! Cost: one or two lowerings more per module of a built unit, one map
//! insert per question and one index probe per name token.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use hd_iface::UnitIface;

use crate::selfhost::{Session, UnitColumns, UnitEntry};
use crate::unit_stage::{ModLines, Source, UnitGoal, bundle, hint_rows, host_rows};
use crate::{NotImplemented, Reads, Run, lock};

/// One built unit's bundle and the views of what the front stage gave.
#[derive(Clone, Debug)]
pub struct ResolveTrace {
    pub unit: String,
    pub bundle: Vec<u8>,
    /// Each section of the unit's interface entry in hexadecimal, then the
    /// interface's hashes.
    pub iface: String,
    /// The columns of `goal module` for each module of the unit, read from
    /// the unit's build.
    pub held: String,
    /// The same of each module lowered over the unit's interface: without
    /// its `tests:` block, and then with it when it has one.
    pub module: String,
}

/// What the stage asked about a unit, and the answers.
pub(crate) type Asked = BTreeMap<String, Vec<u8>>;

/// What a bundle calls the words of a `place` answer.
const PLACE: [&str; 5] = ["unit", "usable", "test", "published", "outside"];

/// Writes down `request` and its `answer`, when a bundle holds it. A job
/// of a traced run asks for what an earlier one did again (`forget`).
pub(crate) fn note(asked: &mut Asked, request: &str, answer: &[u8]) {
    let Some((question, module)) = request.split_once(' ') else {
        return;
    };
    if question == "place" {
        let words = answer.splitn(PLACE.len(), |b| *b == b' ');
        for (question, word) in PLACE.into_iter().zip(words) {
            asked.insert(format!("{question} {module}"), word.to_vec());
        }
    } else if matches!(question, "iface" | "rank") {
        asked.insert(request.to_owned(), answer.to_vec());
    }
}

impl Run<'_> {
    /// Adds the trace of unit `fi`, whose interface is `iface`: the stage
    /// gave `entry` for it and asked `asked`.
    pub(crate) fn trace_unit(
        &self,
        fi: usize,
        iface: &UnitIface,
        entry: &UnitEntry,
        mut asked: Asked,
    ) -> Result<(), NotImplemented> {
        let Some((traces, over)) = &self.resolve_traces else {
            return Ok(());
        };
        let unit = &self.table.units[fi];
        let mut held = format!("unit {}\n", unit.path);
        let mut module = held.clone();
        for &m in &unit.modules {
            let blocks =
                (self.src(m.idx()).items()).any(|c| c.kind() == hd_syntax::SyntaxKind::TestsBlock);
            let mut columns = |stages: &Session, tests: bool| {
                let job = self.modules_job(fi, &[m], UnitGoal::Module, tests, &[]);
                let mut instance = stages.hold(Some(unit.id), None)?;
                let mut seen = |request: &str, answer: &[u8]| note(&mut asked, request, answer);
                let columns = self.answering(
                    (fi, Reads::Module(m.idx())),
                    &mut instance,
                    &mut seen,
                    |instance, serve| instance.resolve(&unit.path, job, serve),
                )?;
                Ok(module_view(
                    &self.table.modules[m.idx()].path,
                    tests,
                    columns,
                ))
            };
            held.push_str(&columns(&self.files.stages, false)?);
            // No job of this instance builds a unit, so it lowers a module
            // over its unit's interface.
            module.push_str(&columns(over, false)?);
            if blocks {
                module.push_str(&columns(over, true)?);
            }
        }
        lock(traces).push(ResolveTrace {
            unit: unit.path.clone(),
            bundle: self.unit_bundle(fi, &asked),
            iface: iface_view(&unit.path, iface, entry),
            held,
            module,
        });
        Ok(())
    }

    /// The bundle of unit `fi`, with the answers `asked`.
    fn unit_bundle(&self, fi: usize, asked: &Asked) -> Vec<u8> {
        let unit = &self.table.units[fi];
        let mods: Vec<_> = (unit.modules.iter())
            .map(|&m| (m, self.table.use_roots(m), self.entering(m.idx())))
            .collect();
        let lines = mods.iter().map(|(m, roots, entering)| ModLines {
            path: &self.table.modules[m.idx()].path,
            tests: false,
            roots,
            session: None,
            source: Source::Text(&self.texts[m.idx()]),
            entering,
            check: None,
        });
        let mut out = bundle(&unit.path, lines);
        if mods.iter().any(|(_, _, entering)| entering.module) {
            out.extend_from_slice(host_rows(&self.names(), &self.profile).as_bytes());
        }
        for (request, answer) in asked {
            out.extend_from_slice(format!("ask {request} ").as_bytes());
            out.extend_from_slice(answer);
            out.push(b'\n');
        }
        out.extend_from_slice(self.trace_hints(fi).as_bytes());
        out.extend_from_slice(b"end\n");
        out
    }

    /// The import index's rows of each name that unit `fi` writes, once
    /// each. Std itself takes no hint.
    fn trace_hints(&self, fi: usize) -> String {
        let mut out = String::new();
        let unit = &self.table.units[fi];
        if unit.path == "std" || unit.path.starts_with("std.") || unit.path.starts_with("std/") {
            return out;
        }
        let mut names = std::collections::BTreeSet::new();
        for m in &unit.modules {
            let src = self.src(m.idx());
            let toks = &src.parse.tokens;
            for (k, kind) in toks.kind.iter().enumerate() {
                if *kind == hd_syntax::TokenKind::Ident {
                    let text = &src.text[toks.start[k] as usize..toks.end[k] as usize];
                    names.insert(text.to_owned());
                }
            }
        }
        let index = self.index();
        for name in names {
            for row in hint_rows(index, &name).lines() {
                let _ = writeln!(out, "ask {row}");
            }
        }
        out
    }
}

fn section(name: &str, bytes: &[u8], out: &mut String) {
    let _ = write!(out, "section {name} ");
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out.push('\n');
}

/// The columns of `goal module` for the module `path`.
fn module_view(path: &str, tests: bool, columns: UnitColumns) -> String {
    let role = if tests { "test" } else { "lib" };
    let mut out = format!("module {path} {role}\n");
    let names = ["items", "documentation", "facts", "uses", "tests"];
    for (name, bytes) in names.into_iter().zip(columns) {
        section(name, bytes.as_deref().unwrap_or_default(), &mut out);
    }
    out
}

/// The sections of the interface entry `entry`, and the hashes of `iface`,
/// which the driver read from it.
fn iface_view(path: &str, iface: &UnitIface, entry: &UnitEntry) -> String {
    let mut out = format!("unit {path}\n");
    let [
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
    ] = &entry.sections;
    for (name, bytes) in [
        ("reads", &entry.reads),
        ("diags", diags),
        ("private", private),
        ("loops", loops),
        ("uses", uses),
        ("mentions", mentions),
        ("items", items),
        ("hidden", hidden),
        ("transitive", transitive),
        ("anchors", anchors),
        ("documentation", docs),
    ] {
        section(name, bytes, &mut out);
    }
    for (name, hash) in [
        ("api", iface.api_hash),
        ("heads", iface.heads_hash),
        ("deep", iface.deep_hash),
        ("visible", iface.visible_hash),
        ("names", iface.names_hash),
    ] {
        let _ = writeln!(out, "{name} {:032x}", hash.0);
    }
    out
}

//! The resolve stage's inputs and views, per built unit, for the
//! self-host harness (`tests/selfhost.rs`, #3384): with
//! [`crate::Packages::resolve_trace`], each unit whose interface a run
//! builds runs [`hd_resolve::lower::scope_stage`] and
//! [`hd_resolve::build_unit`] once more through a world that writes down
//! every question it answers. The unit's bundle is its modules (path, use
//! roots, source) and those answers, which is all the self-hosted stage
//! reads; the views are what the Rust stage made of them.
//!
//! Bundle lines, each unit in build order:
//!
//! ```text
//! unit PATH
//! module PATH TESTS BYTES      then BYTES of source and a newline
//! roots PKG BASE FLOOR ACCESS DOC_TEST
//! dep NAME ROOT
//! dev NAME ROOT CYCLIC
//! ask unit|usable|test|published|outside|iface|rank|leaf KEY ANSWER
//! ask home NAME MODULE DECLARED REEXPORT
//! end
//! ```
//!
//! An answer of `-` is none. `outside`'s answer is the rest of its line.
//! `home` and `leaf` are the std import index's rows of each name a unit
//! outside std writes ([`hd_resolve::iface::ImportIndex::candidates`]).
//! Cost: the scope stage and the unit build once more per built unit, one
//! or two lowerings per module of it,
//! plus one map insert per question and one index probe per name token.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use hd_base::{DefId, SliceSort as _};
use hd_diag::DiagBuf;
use hd_resolve::module_wire::{decode_module, encode_facts};
use hd_resolve::{BindingKind, ModIn, ModuleScope, Names, UnitIface, World};

use crate::unit_stage::{Entering, ModLines, Source};

/// One built unit's bundle and the Rust stage's `scope`, `items` and
/// `iface` views of it.
#[derive(Clone, Debug)]
pub struct ResolveTrace {
    pub unit: String,
    pub bundle: Vec<u8>,
    pub scope: String,
    pub items: String,
    /// Every header diagnostic with its message and fix-its.
    pub diags: String,
    /// The `iface` view, set once the driver has written the unit's
    /// interface ([`ResolveTrace::set_iface`]); a unit whose interface has
    /// no wire form keeps `none`.
    pub iface: String,
    /// Each module lowered over that interface, without its `tests:` block
    /// and then with it when it has one: the columns of `goal module`
    /// ([`ResolveTrace::set_modules`]).
    pub module: String,
    /// The part of `module` without `tests:` blocks, which the unit's own
    /// build gives too.
    pub held: String,
}

impl ResolveTrace {
    /// Sets the `module` and `held` views of the unit with ID and
    /// interface `unit`, from its `count` modules, which `mods` gives with
    /// or without the `tests:` block. The bundle takes the answers their
    /// lowering asked for.
    pub(crate) fn set_modules(
        &mut self,
        names: Names<'_>,
        (unit, iface): (u32, &Arc<UnitIface>),
        world: &dyn World,
        unit_path: &dyn Fn(u32) -> String,
        (count, mods, encode_diags): ModuleInputs<'_, '_>,
    ) {
        let asked = Asked {
            world,
            unit_path,
            answers: Mutex::default(),
        };
        let cx = hd_resolve::Cx {
            names,
            unit,
            world: &asked,
        };
        // The stage reads the unit's names through its interface.
        asked.note("iface", &self.unit, flag(true));
        let uses = use_diags(&cx, &(0..count).map(|k| mods(k, false)).collect::<Vec<_>>());
        for k in 0..count {
            let blocks = |m: &ModIn<'_>| {
                m.src
                    .items()
                    .any(|c| c.kind() == hd_syntax::SyntaxKind::TestsBlock)
            };
            for tests in [false, true] {
                let module = [mods(k, tests)];
                if tests && !blocks(&module[0]) {
                    continue;
                }
                let path = &module[0].path;
                asked.module_unit(path);
                asked.usable(path);
                asked.test_only(path);
                asked.published(path);
                let mut header = DiagBuf::default();
                let out = hd_resolve::lower::build_unit(
                    &cx,
                    &module,
                    Some(Arc::clone(iface)),
                    &mut header,
                );
                let m = &out.modules[0];
                let role = if tests { "test" } else { "lib" };
                let mut text = format!("module {path} {role}\n");
                match hd_resolve::encode_items(&names, &m.items, &[], &[]) {
                    Ok(items) => {
                        let docs = hd_resolve::encode_docs(&m.items);
                        let facts = encode_facts(&names, m);
                        // As the driver reads them, so the reader is
                        // compared too.
                        let file = module[0].src.file;
                        let facts = decode_module(&names, file, [&items, &docs, &facts])
                            .map_or_else(Vec::new, |read| encode_facts(&names, &read));
                        for (name, bytes) in [
                            ("items", items),
                            ("documentation", docs),
                            ("facts", facts),
                            ("uses", encode_diags(k, &uses[k])),
                            ("tests", encode_diags(k, &m.test_diags)),
                        ] {
                            let _ = write!(text, "section {name} ");
                            hex(&bytes, &mut text);
                            text.push('\n');
                        }
                    }
                    Err(_) => text.push_str("none\n"),
                }
                self.module.push_str(&text);
                if !tests {
                    self.held.push_str(&text);
                }
            }
        }
        let mut rows = String::new();
        asked.rows(&mut rows);
        self.add_rows(&rows);
    }

    /// Adds `rows` to the bundle's answers, before its last line, `end`.
    fn add_rows(&mut self, rows: &str) {
        self.bundle.truncate(self.bundle.len() - "end\n".len());
        self.bundle.extend_from_slice(rows.as_bytes());
        self.bundle.extend_from_slice(b"end\n");
    }

    /// Sets the `iface` view: each section of the unit's interface entry
    /// in hexadecimal, then the interface's hashes. `ranks` are the units
    /// it names, by ID, which order its `mentions` section; the bundle
    /// answers them, since a stage knows units by path.
    pub(crate) fn set_iface(
        &mut self,
        sections: &[(&str, &[u8])],
        iface: &UnitIface,
        ranks: &[(String, u32)],
    ) {
        let mut out = format!("unit {}\n", self.unit);
        for (name, bytes) in sections {
            let _ = write!(out, "section {name} ");
            hex(bytes, &mut out);
            out.push('\n');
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
        self.iface = out;
        let mut rows = String::new();
        for (path, id) in ranks {
            let _ = writeln!(rows, "ask rank {path} {id}");
        }
        self.add_rows(&rows);
    }
}

fn hex(bytes: &[u8], out: &mut String) {
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
}

/// How many modules a unit has, each of them with or without its `tests:`
/// block, and the wire form of diagnostics of one.
type ModuleInputs<'a, 't> = (
    usize,
    &'a dyn Fn(usize, bool) -> ModIn<'t>,
    &'a dyn Fn(usize, &DiagBuf) -> Vec<u8>,
);

/// A world that answers as `world` does and writes each answer down, by
/// question and key, once.
struct Asked<'a> {
    world: &'a dyn World,
    unit_path: &'a dyn Fn(u32) -> String,
    answers: Mutex<BTreeMap<(&'static str, String), String>>,
}

impl Asked<'_> {
    fn note(&self, question: &'static str, key: &str, answer: String) {
        self.answers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((question, key.to_owned()), answer);
    }

    /// The answers so far, an `ask` line each.
    fn rows(&self, out: &mut String) {
        let answers = self
            .answers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for ((question, key), answer) in answers.iter() {
            let _ = writeln!(out, "ask {question} {key} {answer}");
        }
    }

    /// The unit of `module`, which the read list tells of every module
    /// the lowering asked about (`Run::read_list`).
    fn note_unit(&self, module: &str) -> Option<u32> {
        let unit = self.world.module_unit(module);
        self.note(
            "unit",
            module,
            unit.map_or_else(|| "-".to_owned(), self.unit_path),
        );
        unit
    }
}

fn flag(b: bool) -> String {
    if b { "1" } else { "0" }.to_owned()
}

impl World for Asked<'_> {
    fn module_unit(&self, module: &str) -> Option<u32> {
        self.note_unit(module)
    }
    fn usable(&self, module: &str) -> bool {
        self.note_unit(module);
        let usable = self.world.usable(module);
        self.note("usable", module, flag(usable));
        usable
    }
    fn test_only(&self, module: &str) -> bool {
        self.note_unit(module);
        let test = self.world.test_only(module);
        self.note("test", module, flag(test));
        test
    }
    fn published(&self, module: &str) -> Option<bool> {
        self.note_unit(module);
        let published = self.world.published(module);
        self.note(
            "published",
            module,
            published.map_or_else(|| "-".to_owned(), flag),
        );
        published
    }
    fn outside_source(&self, module: &str) -> Option<String> {
        let outside = self.world.outside_source(module);
        self.note(
            "outside",
            module,
            outside.clone().unwrap_or_else(|| "-".to_owned()),
        );
        outside
    }
    fn iface(&self, unit: u32) -> Option<Arc<UnitIface>> {
        let iface = self.world.iface(unit);
        self.note("iface", &(self.unit_path)(unit), flag(iface.is_some()));
        iface
    }
    fn import_hints(&self) -> hd_resolve::iface::ImportHints<'_> {
        self.world.import_hints()
    }
}

/// The trace of unit `unit`, at `path`, over `world`: its modules, what each
/// is to the program that the run starts, and the run's host traits.
/// `unit_path` names a unit by its ID.
pub(crate) fn trace(
    names: Names<'_>,
    (unit, path): (u32, &str),
    (mods, entering, profile): (&[ModIn<'_>], &[Entering], &[DefId]),
    world: &dyn World,
    unit_path: &dyn Fn(u32) -> String,
) -> ResolveTrace {
    let asked = Asked {
        world,
        unit_path,
        answers: Mutex::default(),
    };
    let cx = hd_resolve::Cx {
        names,
        unit,
        world: &asked,
    };
    let mut diags = DiagBuf::default();
    let stage = hd_resolve::lower::scope_stage(&cx, mods, &mut diags);
    let scope = scope_view(&names, path, mods, &stage, &diags);
    let mut diags = DiagBuf::default();
    let out = hd_resolve::build_unit(&cx, mods, None, &mut diags);
    let items = items_view(&names, path, mods, &out, &diags);
    let diags = diags_view(path, mods, &out, &diags);
    let mut bundle = crate::unit_stage::bundle(
        path,
        mods.iter().zip(entering).map(|(m, entering)| ModLines {
            path: &m.path,
            tests: m.tests,
            roots: &m.roots,
            session: m
                .session
                .as_deref()
                .map(|s| crate::unit_stage::Session::Bound(&names, s)),
            source: Source::Text(m.src.text),
            entering,
            noted: false,
        }),
    );
    let mut head = if entering.iter().any(|e| e.module) {
        crate::unit_stage::host_rows(&names, profile)
    } else {
        String::new()
    };
    asked.rows(&mut head);
    hint_rows(path, mods, world, &mut head);
    head.push_str("end\n");
    bundle.extend_from_slice(head.as_bytes());
    ResolveTrace {
        unit: path.to_owned(),
        bundle,
        scope,
        items,
        diags,
        iface: format!("unit {path}\nnone\n"),
        module: format!("unit {path}\n"),
        held: format!("unit {path}\n"),
    }
}

/// What the uses of each of a unit's modules `mods` report. A lone module
/// would not see the names of the others.
fn use_diags(cx: &hd_resolve::Cx<'_>, mods: &[ModIn<'_>]) -> Vec<DiagBuf> {
    let mut all = DiagBuf::default();
    hd_resolve::use_diags(cx, mods, &mut all);
    let mut by_module: Vec<DiagBuf> = mods.iter().map(|_| DiagBuf::default()).collect();
    let at: BTreeMap<u32, usize> = mods
        .iter()
        .enumerate()
        .map(|(k, m)| (m.src.file.raw(), k))
        .collect();
    for i in 0..all.len() {
        if let Some(&k) = at.get(&all.primary[i].file.raw()) {
            by_module[k].append_row(&all, i);
        }
    }
    by_module
}

fn binding_kind(kind: BindingKind) -> &'static str {
    match kind {
        BindingKind::Item => "item",
        BindingKind::Module => "module",
        BindingKind::Prelude => "prelude",
        BindingKind::Ambiguous => "ambiguous",
        BindingKind::Poison => "poison",
    }
}

fn origin(origin: hd_resolve::Origin) -> &'static str {
    match origin {
        hd_resolve::Origin::Own => "own",
        hd_resolve::Origin::Use => "use",
        hd_resolve::Origin::PubUse => "pub-use",
        hd_resolve::Origin::Prelude => "prelude",
    }
}

/// One scope's rows, in binding order: name, binding kind, what it names
/// (an item's stable path, a module's path, an ambiguous name's row, or
/// `-`) and origin.
fn scope_rows(names: &Names<'_>, tag: &str, scope: &ModuleScope, out: &mut String) {
    for (r, &name) in scope.name.iter().enumerate() {
        let b = scope.binding[r];
        let target = match b.kind {
            BindingKind::Item | BindingKind::Prelude => {
                names.path(hd_base::DefId::from_raw(b.value))
            }
            BindingKind::Module => scope
                .modules
                .get(b.value as usize)
                .cloned()
                .unwrap_or_else(|| "?".to_owned()),
            BindingKind::Ambiguous => b.value.to_string(),
            BindingKind::Poison => "-".to_owned(),
        };
        let _ = writeln!(
            out,
            "{tag} {} {} {target} {}",
            names.text(name),
            binding_kind(b.kind),
            origin(scope.origin[r])
        );
    }
}

/// The `scope` view of one unit: each module's scope and `tests:` scope,
/// the exports, the private, looping and broken names, and each
/// diagnostic's module, code and span, in report order.
fn scope_view(
    names: &Names<'_>,
    path: &str,
    mods: &[ModIn<'_>],
    stage: &hd_resolve::lower::ScopeStage,
    diags: &DiagBuf,
) -> String {
    let mut out = format!("unit {path}\n");
    for (k, m) in mods.iter().enumerate() {
        let _ = writeln!(out, "module {}", m.path);
        scope_rows(names, "scope", &stage.scopes[k], &mut out);
        if let Some(tests) = &stage.tests[k] {
            scope_rows(names, "tests", tests, &mut out);
        }
    }
    for e in &stage.exports {
        let _ = writeln!(
            out,
            "export {} {} {} {:?}",
            e.module,
            names.text(e.name),
            names.path(e.def),
            e.kind
        );
    }
    for (tag, rows) in [
        ("private", &stage.private_names),
        ("loop", &stage.loop_names),
        ("broken", &stage.broken_names),
    ] {
        for (module, name) in rows {
            let _ = writeln!(out, "{tag} {module} {}", names.text(*name));
        }
    }
    for k in 0..diags.len() {
        let span = diags.primary[k];
        let module = mods
            .iter()
            .find(|m| m.src.file == span.file)
            .map_or("?", |m| m.path.as_str());
        let _ = writeln!(
            out,
            "diag {module} {} {} {}",
            diags.code[k].as_str(),
            span.lo,
            span.hi
        );
    }
    out
}

/// The `items` view of one unit: each module's items in lowering order,
/// each as its path and its interface bytes encoded alone
/// ([`hd_resolve::encode_items`]) in hexadecimal, then each diagnostic's
/// module, code and span, sorted. Every header diagnostic is among them,
/// those of uses and of `tests:` blocks too.
fn items_view(
    names: &Names<'_>,
    path: &str,
    mods: &[ModIn<'_>],
    unit: &hd_resolve::UnitOut,
    diags: &DiagBuf,
) -> String {
    let mut out = format!("unit {path}\n");
    for (m, o) in mods.iter().zip(&unit.modules) {
        let _ = writeln!(out, "module {}", m.path);
        for item in &o.items {
            let _ = write!(out, "item {} ", names.path(item.def));
            match hd_resolve::encode_items(names, [item], &[], &[]) {
                Ok(bytes) => hex(&bytes, &mut out),
                Err(_) => out.push('-'),
            }
            out.push('\n');
        }
    }
    let mut rows = Vec::new();
    let tests = unit.modules.iter().map(|m| &m.test_diags);
    for diags in [diags, &unit.use_diags].into_iter().chain(tests) {
        for (span, code) in diags.primary.iter().zip(&diags.code) {
            let module = mods.iter().position(|m| m.src.file == span.file);
            rows.push((module, span.lo, span.hi, code.as_str()));
        }
    }
    rows.sort_stable();
    for (module, lo, hi, code) in rows {
        let module = module.map_or("?", |k| mods[k].path.as_str());
        let _ = writeln!(out, "diag {module} {code} {lo} {hi}");
    }
    out
}

/// The import index's rows of each name `mods` write, once each. Std
/// itself takes no hint.
fn hint_rows(path: &str, mods: &[ModIn<'_>], world: &dyn World, out: &mut String) {
    if path == "std" || path.starts_with("std.") || path.starts_with("std/") {
        return;
    }
    let mut names = std::collections::BTreeSet::new();
    for m in mods {
        let toks = &m.src.parse.tokens;
        for (k, kind) in toks.kind.iter().enumerate() {
            if *kind == hd_syntax::TokenKind::Ident {
                names.insert(&m.src.text[toks.start[k] as usize..toks.end[k] as usize]);
            }
        }
    }
    for name in names {
        for row in crate::unit_stage::hint_rows(world.import_hints().index(), name).lines() {
            let _ = writeln!(out, "ask {row}");
        }
    }
}

/// `text` on one line.
fn one_line(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

/// The `diags` view of one unit: every header diagnostic as a user reads
/// it, in report order: the interface's own, those of uses, then each
/// module's `tests:` block's. Each is its module, code, span and message,
/// then a line per fix-it and per edit.
fn diags_view(
    path: &str,
    mods: &[ModIn<'_>],
    unit: &hd_resolve::UnitOut,
    diags: &DiagBuf,
) -> String {
    let mut out = format!("unit {path}\n");
    let tests = unit.modules.iter().map(|m| &m.test_diags);
    for diags in [diags, &unit.use_diags].into_iter().chain(tests) {
        for k in 0..diags.len() {
            let span = diags.primary[k];
            let module = mods
                .iter()
                .find(|m| m.src.file == span.file)
                .map_or("?", |m| m.path.as_str());
            let _ = writeln!(
                out,
                "diag {module} {} {} {} {}",
                diags.code[k].as_str(),
                span.lo,
                span.hi,
                one_line(diags.get_text(diags.message[k]))
            );
            let fixes = diags.fixes[k];
            for f in (fixes.start..fixes.start + fixes.len).map(|f| f as usize) {
                let safety = match diags.fix_safety[f] {
                    hd_diag::FixSafety::Exact => "exact",
                    hd_diag::FixSafety::Suggestion => "suggestion",
                };
                let title = one_line(diags.get_text(diags.fix_title[f]));
                let _ = writeln!(out, "fix {safety} {title}");
                for e in &diags.edits[diags.fix_edits[f].range()] {
                    let text = one_line(diags.get_text(e.text));
                    let _ = writeln!(out, "edit {} {} {text}", e.span.lo, e.span.hi);
                }
            }
        }
    }
    out
}

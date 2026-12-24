//! The resolve stage's inputs and scope view, per built unit, for the
//! self-host harness (`tests/selfhost.rs`, #3384): with
//! [`crate::Packages::resolve_trace`], each unit whose interface a run
//! builds runs [`hd_resolve::lower::scope_stage`] once more through a
//! world that writes down every question it answers. The unit's bundle
//! is its modules (path, use roots, source) and those answers, which is
//! all the self-hosted stage reads; the view is what the Rust stage
//! made of them.
//!
//! Bundle lines, each unit in build order:
//!
//! ```text
//! unit PATH
//! module PATH TESTS BYTES      then BYTES of source and a newline
//! roots PKG BASE FLOOR ACCESS DOC_TEST
//! dep NAME ROOT
//! dev NAME ROOT CYCLIC
//! ask unit|usable|test|published|outside|iface KEY ANSWER
//! end
//! ```
//!
//! An answer of `-` is none. `outside`'s answer is the rest of its line.
//! Cost: the scope stage once more per built unit, plus one map insert
//! per question.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use hd_diag::DiagBuf;
use hd_resolve::{BindingKind, ModIn, ModuleScope, Names, UnitIface, World};

/// One built unit's bundle and the Rust stage's `scope` view of it.
#[derive(Clone, Debug)]
pub struct ResolveTrace {
    pub unit: String,
    pub bundle: Vec<u8>,
    pub scope: String,
}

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
}

fn flag(b: bool) -> String {
    if b { "1" } else { "0" }.to_owned()
}

impl World for Asked<'_> {
    fn module_unit(&self, module: &str) -> Option<u32> {
        let unit = self.world.module_unit(module);
        self.note(
            "unit",
            module,
            unit.map_or_else(|| "-".to_owned(), self.unit_path),
        );
        unit
    }
    fn usable(&self, module: &str) -> bool {
        let usable = self.world.usable(module);
        self.note("usable", module, flag(usable));
        usable
    }
    fn test_only(&self, module: &str) -> bool {
        let test = self.world.test_only(module);
        self.note("test", module, flag(test));
        test
    }
    fn published(&self, module: &str) -> Option<bool> {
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

/// The trace of unit `unit`, at `path`, whose modules are `mods`, over
/// `world`; `unit_path` names a unit by its ID.
pub(crate) fn trace(
    names: Names<'_>,
    (unit, path): (u32, &str),
    mods: &[ModIn<'_>],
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
    let mut bundle = Vec::new();
    let mut head = format!("unit {path}\n");
    for m in mods {
        let _ = writeln!(
            head,
            "module {} {} {}",
            m.path,
            u8::from(m.tests),
            m.src.text.len()
        );
        bundle.extend_from_slice(head.as_bytes());
        bundle.extend_from_slice(m.src.text.as_bytes());
        head.clear();
        head.push('\n');
        let r = &m.roots;
        let access = match r.access {
            hd_project::DevAccess::None => "none",
            hd_project::DevAccess::Unit => "unit",
            hd_project::DevAccess::All => "all",
        };
        let _ = writeln!(
            head,
            "roots {} {} {} {access} {}",
            r.pkg,
            r.base,
            r.floor,
            u8::from(r.doc_test)
        );
        for (name, root) in &r.deps {
            let _ = writeln!(head, "dep {name} {root}");
        }
        for (name, root, cyclic) in &r.dev {
            let _ = writeln!(head, "dev {name} {root} {}", u8::from(*cyclic));
        }
    }
    let answers = asked
        .answers
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for ((question, key), answer) in &answers {
        let _ = writeln!(head, "ask {question} {key} {answer}");
    }
    head.push_str("end\n");
    bundle.extend_from_slice(head.as_bytes());
    ResolveTrace {
        unit: path.to_owned(),
        bundle,
        scope: scope_view(&names, path, mods, &stage, &diags),
    }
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

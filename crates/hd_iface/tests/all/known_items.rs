//! T2: every std item that the compiler names is declared.
//!
//! A std rename leaves a known path that nothing declares, and every
//! recognition site compares ids, so the check it backs silently turns off.
//! This test reads the names in the stages' sources
//! (`selfhost/src/resolve/names.hd` and the two files that add to it), and
//! looks for the declaration of each in the module of std that it says, whose
//! source shows its private items too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hd_base::PathId;
use hd_iface::known::ENTRY_MODULE;
use hd_intern::{PathKind, PathTable};

/// The module that `dotted` spells, its package first.
fn module_in(paths: &PathTable, dotted: &str) -> PathId {
    let mut at = PathId::NONE;
    for (k, segment) in dotted.split('.').enumerate() {
        let kind = if k == 0 {
            PathKind::Package
        } else {
            PathKind::Module
        };
        at = paths.intern(at, kind, segment);
    }
    at
}

/// The names of `text`, hd source, by the binding or the field that holds
/// each, with those of `known` for what it reads of an earlier file's: the
/// calls of `Paths.intern`, `Paths.item` and `module_in` with literal names.
/// One whose owner is no such name, as in a loop, is left out.
fn named(
    text: &str,
    paths: &PathTable,
    known: &BTreeMap<String, PathId>,
) -> BTreeMap<String, PathId> {
    let module = |dotted: &str| module_in(paths, dotted);
    let mut out: BTreeMap<String, PathId> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((name, value)) = line.split_once(" := ").or_else(|| line.split_once(": ")) else {
            continue;
        };
        let literals: Vec<&str> = value.split('"').skip(1).step_by(2).collect();
        let owner = || {
            let owner = value.split_once('(')?.1.split(',').next()?;
            let earlier = owner.strip_prefix("std.");
            (out.get(owner)).or_else(|| known.get(earlier?)).copied()
        };
        let made = if value.starts_with("module_in(") {
            Some(module(literals[0]))
        } else if value.starts_with("paths.item(") {
            let [package, inner, item] = literals[..] else {
                panic!("`{line}` names an item by three literals");
            };
            Some(paths.intern(module(&format!("{package}.{inner}")), PathKind::Item, item))
        } else if let ([segment], true) = (&literals[..], value.starts_with("paths.intern(")) {
            let kind = match value.split(", ").nth(1) {
                Some("ITEM") => PathKind::Item,
                Some("MEMBER") => PathKind::Member,
                Some("IMPL" | "IMPL_PATH") => PathKind::Impl,
                kind => panic!("`{line}` names a path of kind {kind:?}"),
            };
            owner().map(|owner| paths.intern(owner, kind, segment))
        } else {
            None
        };
        if let Some(made) = made {
            out.insert(name.to_owned(), made);
        }
    }
    out
}

/// The file of the checkout at `below`.
fn file(below: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(below)
}

/// The source of `module`, a dotted path under `std`; `None` for one that std
/// does not have.
fn source(module: &str) -> Option<String> {
    let inner = module.strip_prefix("std")?.replace('.', "/");
    // The entry's module is the driver's own.
    let places = if module == ENTRY_MODULE {
        vec!["crates/hd_driver/src/rt_entry.hd".to_owned()]
    } else {
        vec![
            format!("lib/std{inner}.hd"),
            format!("lib/std{inner}/mod.hd"),
        ]
    };
    (places.iter()).find_map(|at| std::fs::read_to_string(file(at)).ok())
}

/// Whether `text`, a module's source, declares `name`, of `kind`: a type, a
/// function or a method by a keyword before it, a field by its colon, and an
/// implementation by its head.
fn declares(text: &str, kind: PathKind, name: &str) -> bool {
    if kind == PathKind::Impl {
        return text.contains(&format!("{name}:"));
    }
    let ends = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    let words = ["fn", "struct", "enum", "trait", "type", "newtype", "let"];
    text.match_indices(name).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + name.len()..]);
        let line = before.rsplit('\n').next().unwrap_or_default();
        let keyword = words.iter().any(|word| {
            line.strip_suffix(' ')
                .is_some_and(|line| line.ends_with(word))
        });
        let field = kind == PathKind::Member && matches!(line.trim(), "" | "pub");
        ends(after) && (keyword || field && after.starts_with(':'))
    })
}

#[test]
fn every_known_item_is_declared() {
    let paths = PathTable::new();
    let stage = |below: &str| {
        let path = file("selfhost/src").join(below);
        let text = std::fs::read_to_string(&path);
        let text = text.unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        // Its own tests name items of other packages.
        let end = text.find("\ntests:").unwrap_or(text.len());
        text[..end].to_owned()
    };
    // The modules that every program has.
    let settings = stage("modules/settings.hd");
    let listed = settings.split_once("ITEM_MODULES: List[string] = [");
    let listed = listed.and_then(|(_, rest)| rest.split_once(']')).unwrap().0;
    for module in listed.split('"').skip(1).step_by(2) {
        assert!(source(module).is_some(), "std has no module `{module}`");
    }
    // What the compiler declares beside a module's source, and the owner of
    // every alias's parameters, which nothing declares.
    let seeds = stage("resolve/known.hd");
    let supplies = |name: &str| name == "'alias" || seeds.contains(&format!("\"{name}\""));
    let first = named(&stage("resolve/names.hd"), &paths, &BTreeMap::new());
    let mut all = vec![("resolve/names.hd", 100, first.clone())];
    for (file, least) in [("program/facts.hd", 10), ("mono/std_items.hd", 30)] {
        all.push((file, least, named(&stage(file), &paths, &first)));
    }
    let mut absent = Vec::new();
    for (file, least, names) in &all {
        assert!(names.len() >= *least, "{file}: {} names", names.len());
        for (name, &path) in names {
            let mut module = path;
            while !matches!(paths.kind(module), PathKind::Module | PathKind::Package) {
                module = paths.parent(module);
            }
            let dotted = paths.display(module).to_string().replace('/', ".");
            let declared = source(&dotted).is_some_and(|text| {
                let (kind, name) = (paths.kind(path), paths.segment(path));
                path == module || supplies(name) || declares(&text, kind, name)
            });
            if !declared {
                absent.push(format!("{file}: `{name}`, {}", paths.display(path)));
            }
        }
    }
    assert!(absent.is_empty(), "no std item is\n{}", absent.join("\n"));
}

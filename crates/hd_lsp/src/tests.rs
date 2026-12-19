//! Sessions over an in-memory project: what hover and definition answer,
//! that they read unsaved text, and what a request costs the analysis.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::ide::Kind;
use hd_driver::{Host, Packages};
use hd_project::MemorySources;
use ls_types::{
    CompletionItemKind, CompletionParams, CompletionResponse, GotoDefinitionParams,
    GotoDefinitionResponse, HoverContents, HoverParams, Position,
};
use serde_json::json;

use crate::analysis::{self, Location, Project, Projects, Session};
use crate::server::Server;

/// One package, `app`, whose files sit under `/p/` on a pretend disk.
struct Memory {
    sources: MemorySources,
    store: MemoryStore,
}

impl Memory {
    fn new(files: &[(&str, &str)]) -> Self {
        let mut sources = MemorySources::named("lsp-test");
        for (path, text) in files {
            sources.insert(path, text);
        }
        Memory {
            sources,
            store: MemoryStore::default(),
        }
    }
}

impl Projects for Memory {
    fn locate(&self, path: &str) -> Option<Location> {
        Some(Location {
            root: "app".to_owned(),
            file: path.strip_prefix("/p/")?.to_owned(),
        })
    }
    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>)) {
        if root != "app" {
            return run(Err(format!("no project {root}")));
        }
        let path_of = |p: &str| Some(format!("/p/{p}"));
        run(Ok(Project {
            host: Host::serial(hd_testkit::std_library(), &self.sources, &self.store),
            package: "app",
            packages: Packages::default(),
            problems: Vec::new(),
            path_of: &path_of,
        }));
    }
}

const SHAPES: &str = include_str!("tests/shapes.hd");
const LIB: &str = include_str!("tests/lib.hd");

/// An initialized server with `src/lib.hd` open as `text`.
fn opened(disk: &Memory, text: &str) -> Server {
    let mut server = Server::new("0.0.0");
    server
        .initialize(&serde_json::from_value(json!({"capabilities": {}})).unwrap())
        .unwrap();
    server.did_open(
        disk,
        serde_json::from_value(json!({"textDocument": {
            "uri": "file:///p/src/lib.hd", "languageId": "hd", "version": 1, "text": text
        }}))
        .unwrap(),
    );
    server
}

fn at(line: u32, character: u32) -> serde_json::Value {
    json!({"textDocument": {"uri": "file:///p/src/lib.hd"}, "position": {"line": line, "character": character}})
}

fn hover(server: &mut Server, disk: &Memory, line: u32, character: u32) -> Option<String> {
    let params: HoverParams = serde_json::from_value(at(line, character)).unwrap();
    let hover = server.hover(disk, &params).unwrap()?;
    match hover.contents {
        HoverContents::Markup(m) => Some(m.value),
        other => panic!("{other:?}"),
    }
}

/// A hover's code block and the doc after it.
fn parts(shown: &str) -> (&str, &str) {
    let rest = shown.strip_prefix("```hd\n").expect("a code block");
    let (code, doc) = rest.split_once("\n```").expect("a closed code block");
    (code, doc.trim_start())
}

fn definition(
    server: &mut Server,
    disk: &Memory,
    line: u32,
    character: u32,
) -> Option<(String, Position)> {
    let params: GotoDefinitionParams = serde_json::from_value(at(line, character)).unwrap();
    match server.goto_definition(disk, &params).unwrap()? {
        GotoDefinitionResponse::Scalar(l) => Some((l.uri.as_str().to_owned(), l.range.start)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn hover_shows_an_items_signature_and_doc_and_definition_finds_it() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `area` in `shapes.area(twice)`.
    let shown = hover(&mut server, &disk, 4, 12).expect("hover");
    assert_eq!(
        parts(&shown),
        ("pub fn area(side: i64) -> i64", "The area of a square.")
    );
    let (uri, start) = definition(&mut server, &disk, 4, 12).expect("definition");
    assert_eq!(uri, "file:///p/src/shapes.hd");
    assert_eq!(start.line, 1);
}

#[test]
fn hover_shows_a_locals_type_and_definition_finds_its_binding() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `twice` after `+`.
    assert_eq!(
        hover(&mut server, &disk, 4, 26).as_deref(),
        Some("```hd\nlet twice: i64\n```")
    );
    let (uri, start) = definition(&mut server, &disk, 4, 26).expect("definition");
    assert_eq!(uri, "file:///p/src/lib.hd");
    assert_eq!(
        start,
        Position {
            line: 3,
            character: 8
        }
    );
    // A parameter.
    assert_eq!(
        hover(&mut server, &disk, 3, 16).as_deref(),
        Some("```hd\nlet n: i64\n```")
    );
}

#[test]
fn nothing_shows_where_no_name_is() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    assert_eq!(hover(&mut server, &disk, 1, 0), None);
    assert_eq!(definition(&mut server, &disk, 2, 0), None);
}

#[test]
fn hover_reads_the_unsaved_text() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // Rename the local in the buffer only.
    server.did_change(
        serde_json::from_value(json!({
            "textDocument": {"uri": "file:///p/src/lib.hd", "version": 2},
            "contentChanges": [{"text": include_str!("tests/renamed.hd")}]
        }))
        .unwrap(),
    );
    assert_eq!(
        hover(&mut server, &disk, 2, 5).as_deref(),
        Some("```hd\nlet label: string\n```")
    );
}

/// Module `n` of a numbered package: `pub fn fN() -> i64` returning `N`,
/// with `tail` after it.
fn numbered(n: &str, tail: &str) -> String {
    include_str!("tests/numbered.hd").replace('N', n).replacen(
        &format!("    {n}\n"),
        &format!("    {n}{tail}\n"),
        1,
    )
}

#[test]
fn a_request_after_an_edit_rechecks_only_the_edited_module() {
    let mut files = vec![("src/lib.hd".to_owned(), String::new())];
    let mut lib = String::new();
    for i in 0..20 {
        let _ = writeln!(lib, "use pkg.m{i}");
        files.push((format!("src/m{i}.hd"), numbered(&i.to_string(), "")));
    }
    files[0].1 = lib;
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let disk = Memory::new(&refs);
    let session = Session::default();
    let run = |text: &str| {
        let mut found = None;
        disk.load("app", &mut |p| {
            found = analysis::resolve(
                &session,
                p.expect("project"),
                &[("src/lib.hd", &files[0].1), ("src/m3.hd", text)],
                "src/m3.hd",
                8,
            )
            .expect("loads");
        });
        found.expect("a name at the offset")
    };
    let cold = run(&numbered("3", ""));
    assert_eq!(cold.reference.name, "f3");
    assert_eq!(cold.reference.kind, Kind::Item);
    assert!(
        cold.counters.modules_checked.len() >= 21,
        "{:?}",
        cold.counters.modules_checked
    );
    // Unchanged: nothing is checked again.
    let same = run(&numbered("3", ""));
    assert!(
        same.counters.modules_checked.is_empty(),
        "{:?}",
        same.counters.modules_checked
    );
    // A body edit checks its module alone and builds no interface.
    let warm = run(&numbered("3", " + 0"));
    assert_eq!(warm.counters.modules_checked, ["app.m3"]);
    assert!(
        warm.counters.ifaces_built.is_empty(),
        "{:?}",
        warm.counters.ifaces_built
    );
}

const DEMO: &str = include_str!("tests/demo.hd");

#[test]
fn hover_and_definition_find_an_item_of_the_same_module() {
    let disk = Memory::new(&[("src/lib.hd", DEMO)]);
    let mut server = opened(&disk, DEMO);
    let shown = hover(&mut server, &disk, 5, 10).expect("hover");
    assert_eq!(
        parts(&shown),
        ("fn double(x: i32) -> i32", "Doubles a number.")
    );
    let (uri, start) = definition(&mut server, &disk, 5, 10).expect("definition");
    assert_eq!(
        (uri.as_str(), start),
        ("file:///p/src/lib.hd", Position::new(1, 3))
    );
}

const POINT: &str = include_str!("tests/point.hd");

#[test]
fn a_method_and_a_field_show_their_declarations() {
    let disk = Memory::new(&[("src/lib.hd", POINT)]);
    let mut server = opened(&disk, POINT);
    // `twice` in `p.twice()`.
    let shown = hover(&mut server, &disk, 10, 16).expect("hover");
    assert_eq!(parts(&shown), ("fn twice(self) -> i64", "Twice x."));
    let (_, start) = definition(&mut server, &disk, 10, 16).expect("definition");
    assert_eq!(start, Position::new(6, 7));
    // `x` in `p.x`.
    let shown = hover(&mut server, &disk, 11, 14).expect("hover");
    assert_eq!(parts(&shown), ("x: i64", "Across."));
    let (_, start) = definition(&mut server, &disk, 11, 14).expect("definition");
    assert_eq!(start, Position::new(2, 4));
}

const COMPLETE: &str = include_str!("tests/complete.hd");

/// The labels and kinds a completion at `(line, character)` of `text`,
/// open as `src/lib.hd`, offers.
fn complete(text: &str, line: u32, character: u32) -> Vec<(String, Option<CompletionItemKind>)> {
    let disk = Memory::new(&[("src/lib.hd", text), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, text);
    let params: CompletionParams = serde_json::from_value(at(line, character)).unwrap();
    match server.completion(&disk, &params).unwrap() {
        Some(CompletionResponse::Array(items)) => {
            items.into_iter().map(|i| (i.label, i.kind)).collect()
        }
        other => panic!("{other:?}"),
    }
}

fn has(
    items: &[(String, Option<CompletionItemKind>)],
    label: &str,
    kind: CompletionItemKind,
) -> bool {
    items.iter().any(|(l, k)| l == label && *k == Some(kind))
}

#[test]
fn completion_after_a_dot_offers_the_fields_and_methods_of_the_receivers_type() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    let items = complete(&text, 13, 14);
    assert!(has(&items, "x", CompletionItemKind::FIELD), "{items:?}");
    assert!(
        has(&items, "twice", CompletionItemKind::METHOD),
        "{items:?}"
    );
    // A name being written after the dot gets the same list.
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.tw)");
    let items = complete(&text, 13, 16);
    assert!(
        has(&items, "twice", CompletionItemKind::METHOD),
        "{items:?}"
    );
}

/// Only the methods a call on the receiver resolves are offered: `p.` on
/// a plain struct offers its own members, not the built-in types' or the
/// blanket impls', and a derive adds exactly the derived trait's methods.
#[test]
fn completion_after_a_dot_offers_only_the_methods_the_receiver_has() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    assert_eq!(
        complete(&text, 13, 14),
        [
            ("twice".to_owned(), Some(CompletionItemKind::METHOD)),
            ("x".to_owned(), Some(CompletionItemKind::FIELD)),
        ]
    );
    let text = text.replace("struct P:", "@derive(Eq)\nstruct P:");
    let items = complete(&text, 14, 14);
    let methods: Vec<&str> = items
        .iter()
        .filter(|(_, k)| *k == Some(CompletionItemKind::METHOD))
        .map(|(l, _)| l.as_str())
        .collect();
    assert_eq!(methods, ["eq", "twice"], "{items:?}");
    // A field and a method may share a name; both are offered.
    let text = text.replace(
        "impl P:",
        "impl P:\n    fn x(self) -> i64:\n        self.x\n",
    );
    let items = complete(&text, 17, 14);
    assert!(has(&items, "x", CompletionItemKind::FIELD), "{items:?}");
    assert!(has(&items, "x", CompletionItemKind::METHOD), "{items:?}");
}

#[test]
fn completion_after_a_module_name_offers_its_public_items() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "shapes.");
    let items = complete(&text, 13, 11);
    assert_eq!(
        items,
        [("area".to_owned(), Some(CompletionItemKind::VALUE))]
    );
}

#[test]
fn completion_elsewhere_offers_the_names_in_scope() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(co)");
    let items = complete(&text, 13, 14);
    for (label, kind) in [
        ("count", CompletionItemKind::VARIABLE),
        ("p", CompletionItemKind::VARIABLE),
        ("P", CompletionItemKind::VALUE),
        ("main", CompletionItemKind::VALUE),
        ("println", CompletionItemKind::VALUE),
        ("shapes", CompletionItemKind::MODULE),
    ] {
        assert!(has(&items, label, kind), "{label}: {items:?}");
    }
    // A local of another function is not in scope.
    assert!(!items.iter().any(|(l, _)| l == "side"), "{items:?}");
}

#[test]
fn completion_in_a_use_path_offers_modules() {
    let text = COMPLETE.replace("use pkg.shapes", "use pkg.");
    let items = complete(&text, 0, 8);
    assert!(
        has(&items, "shapes", CompletionItemKind::MODULE),
        "{items:?}"
    );
    let text = COMPLETE.replace("use pkg.shapes", "use std.coll");
    let items = complete(&text, 0, 12);
    assert!(
        has(&items, "collections", CompletionItemKind::MODULE),
        "{items:?}"
    );
}

#[test]
fn a_completion_checks_the_queried_module_again_and_reads_the_rest() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    let disk = Memory::new(&[("src/lib.hd", &text), ("src/shapes.hd", SHAPES)]);
    let session = Session::default();
    let run = || {
        let mut found = None;
        disk.load("app", &mut |p| {
            found = Some(
                analysis::complete(
                    &session,
                    p.expect("project"),
                    &[("src/lib.hd".to_owned(), text.clone())],
                    "src/lib.hd",
                    174,
                )
                .expect("loads"),
            );
        });
        found.expect("a completion")
    };
    let cold = run();
    assert!(cold.candidates.iter().any(|c| c.name == "twice"));
    // Warm: only the queried module is checked, its facts kept.
    let warm = run();
    assert_eq!(warm.counters.modules_checked, ["app"]);
    assert!(
        warm.counters.ifaces_built.is_empty(),
        "{:?}",
        warm.counters.ifaces_built
    );
    assert_eq!(warm.candidates, cold.candidates);
}

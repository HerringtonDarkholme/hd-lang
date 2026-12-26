//! Sessions over an in-memory project: what hover and definition answer,
//! that they read unsaved text, and what a request costs the analysis.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::ide::Kind;
use hd_driver::{Host, Packages};
use hd_project::MemorySources;
use ls_types::{
    CompletionItemKind, CompletionParams, GotoDefinitionParams, GotoDefinitionResponse,
    HoverContents, HoverParams, Position,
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
    let mut server = Server::new("0.0.0").with_documentation(Box::new(hd_testkit::documentation));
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
const COMPLETE_DERIVED: &str = include_str!("tests/complete_derived.hd");

/// The labels and kinds a completion at `(line, character)` of `text`,
/// open as `src/lib.hd`, offers.
fn complete(text: &str, line: u32, character: u32) -> Vec<(String, Option<CompletionItemKind>)> {
    let disk = Memory::new(&[("src/lib.hd", text), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, text);
    let params: CompletionParams = serde_json::from_value(at(line, character)).unwrap();
    match server.completion(&disk, &params).unwrap() {
        Some(items) => items
            .into_iter()
            .map(|o| (o.item.label, o.item.kind))
            .collect(),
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
/// blanket impls', and `clone`, which every such struct has
/// (`ref.clone.auto`). A derive adds exactly the derived trait's methods.
#[test]
fn completion_after_a_dot_offers_only_the_methods_the_receiver_has() {
    let text = COMPLETE.replace("println(p.twice().to_string())", "println(p.)");
    assert_eq!(
        complete(&text, 13, 14),
        [
            ("clone".to_owned(), Some(CompletionItemKind::METHOD)),
            ("twice".to_owned(), Some(CompletionItemKind::METHOD)),
            ("x".to_owned(), Some(CompletionItemKind::FIELD)),
        ]
    );
    // `@derive(Eq)` adds exactly `eq`; a field and a method may share a
    // name, and both are offered.
    let text = COMPLETE_DERIVED.replace("println(p.twice().to_string())", "println(p.)");
    assert_eq!(
        complete(&text, 15, 14),
        [
            ("clone".to_owned(), Some(CompletionItemKind::METHOD)),
            ("eq".to_owned(), Some(CompletionItemKind::METHOD)),
            ("twice".to_owned(), Some(CompletionItemKind::METHOD)),
            ("x".to_owned(), Some(CompletionItemKind::FIELD)),
            ("x".to_owned(), Some(CompletionItemKind::METHOD)),
        ]
    );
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

const AREA_USER: &str = include_str!("tests/area_user.hd");

/// `textDocument/references` at a position of `src/lib.hd`: each place
/// as its file and `line:character` start.
fn references(
    server: &mut Server,
    disk: &Memory,
    (line, character): (u32, u32),
    include_declaration: bool,
) -> Vec<(String, u32, u32)> {
    let mut params = at(line, character);
    params["context"] = json!({"includeDeclaration": include_declaration});
    let params: ls_types::ReferenceParams = serde_json::from_value(params).unwrap();
    server
        .references(disk, &params)
        .unwrap()
        .unwrap_or_default()
        .into_iter()
        .map(|l| {
            let file = l.uri.as_str().trim_start_matches("file:///p/").to_owned();
            (file, l.range.start.line, l.range.start.character)
        })
        .collect()
}

#[test]
fn references_find_an_items_uses_across_the_package() {
    let disk = Memory::new(&[
        ("src/lib.hd", LIB),
        ("src/shapes.hd", SHAPES),
        ("src/area_user.hd", AREA_USER),
    ]);
    let mut server = opened(&disk, LIB);
    // `area` in `shapes.area(twice)`: its call there, the `use` and both
    // calls in `area_user.hd`, and with the declaration, its name in
    // `shapes.hd`.
    let uses = [
        ("src/area_user.hd".to_owned(), 0, 16),
        ("src/area_user.hd".to_owned(), 3, 4),
        ("src/area_user.hd".to_owned(), 3, 14),
        ("src/lib.hd".to_owned(), 4, 11),
    ];
    assert_eq!(references(&mut server, &disk, (4, 12), false), uses);
    let mut with = uses.to_vec();
    with.push(("src/shapes.hd".to_owned(), 1, 7));
    assert_eq!(references(&mut server, &disk, (4, 12), true), with);
}

/// A module with a check error keeps its uses of a method, which only
/// its checked bodies name: `user.hd`'s `wrong` returns `b.grow()` as a
/// string, and its three calls are found from `lib.hd`, cold and from
/// the cache.
#[test]
fn references_find_uses_in_another_module_with_errors() {
    let lib = include_str!("tests/boxes_lib.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", lib),
        ("src/boxes.hd", include_str!("tests/boxes.hd")),
        ("src/user.hd", include_str!("tests/boxes_user_errors.hd")),
    ]);
    let mut server = opened(&disk, lib);
    let uses = [
        ("src/lib.hd".to_owned(), 3, 6),
        ("src/user.hd".to_owned(), 3, 6),
        ("src/user.hd".to_owned(), 3, 17),
        ("src/user.hd".to_owned(), 6, 6),
    ];
    for _ in 0..2 {
        assert_eq!(references(&mut server, &disk, (3, 7), false), uses);
    }
}

#[test]
fn references_find_a_locals_uses_in_its_function() {
    let disk = Memory::new(&[("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, LIB);
    // `twice` after `+`: its binding, and its two reads.
    assert_eq!(
        references(&mut server, &disk, (4, 26), true),
        [
            ("src/lib.hd".to_owned(), 3, 8),
            ("src/lib.hd".to_owned(), 4, 16),
            ("src/lib.hd".to_owned(), 4, 25),
        ]
    );
    assert_eq!(
        references(&mut server, &disk, (4, 26), false),
        [
            ("src/lib.hd".to_owned(), 4, 16),
            ("src/lib.hd".to_owned(), 4, 25),
        ]
    );
    // No name there: `null`, shown as no places.
    assert_eq!(references(&mut server, &disk, (0, 0), true), []);
}

/// References from a use and from the declaration agree: a field's
/// include its label in a struct literal, a method's its call, a type's
/// its `impl` and its literal; a module's name answers none.
#[test]
fn references_find_members_and_types_from_a_use_or_the_declaration() {
    let disk = Memory::new(&[("src/lib.hd", COMPLETE), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, COMPLETE);
    let at = |places: &[(u32, u32)]| -> Vec<(String, u32, u32)> {
        places
            .iter()
            .map(|&(l, c)| ("src/lib.hd".to_owned(), l, c))
            .collect()
    };
    // `x`: `self.x`, then its declaration `x: i64`.
    let x = at(&[(4, 4), (8, 13), (11, 16)]);
    assert_eq!(references(&mut server, &disk, (8, 13), true), x);
    assert_eq!(references(&mut server, &disk, (4, 4), true), x);
    // `twice`: the call, then `fn twice`.
    let twice = at(&[(7, 7), (13, 14)]);
    assert_eq!(references(&mut server, &disk, (13, 15), true), twice);
    assert_eq!(references(&mut server, &disk, (7, 8), true), twice);
    // `P`: `struct P`, then `P { x: 1 }`.
    let p = at(&[(2, 7), (6, 5), (11, 12)]);
    assert_eq!(references(&mut server, &disk, (2, 7), true), p);
    assert_eq!(references(&mut server, &disk, (11, 12), true), p);
    // `shapes` in `use pkg.shapes`.
    assert_eq!(references(&mut server, &disk, (0, 8), true), []);
}

/// `grammar.recovery.unclosed`: a delimiter still open where the input
/// or the function ends closes there, so `.` in it completes as if it
/// were closed: in a call, a list, a struct literal and nested calls.
#[test]
fn completion_inside_a_delimiter_left_open_offers_the_members() {
    let members = [
        ("clone".to_owned(), Some(CompletionItemKind::METHOD)),
        ("twice".to_owned(), Some(CompletionItemKind::METHOD)),
        ("x".to_owned(), Some(CompletionItemKind::FIELD)),
    ];
    for written in [
        "println(p.",
        "let l = [p.",
        "let q = P { x: p.",
        "println(shapes.area(p.",
    ] {
        let text = COMPLETE.replace("println(p.twice().to_string())", written);
        let col = 4 + u32::try_from(written.len()).unwrap();
        assert_eq!(complete(&text, 13, col), members, "{written}");
    }
    // Mid-file: the delimiter's scope ends at the next item.
    let text = include_str!("tests/complete_unclosed.hd");
    assert_eq!(complete(text, 13, 14), members);
}

/// A check error anywhere leaves hover to every name that resolved: an
/// error in an earlier function, in the hovered one after the name, in a
/// later one, and in another module (the owner's `s.split(",")` case).
#[test]
fn hover_answers_in_a_module_with_errors() {
    let text = include_str!("tests/hover_errors.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", text),
        ("src/other.hd", include_str!("tests/hover_errors_other.hd")),
    ]);
    let mut server = opened(&disk, text);
    let split = hover(&mut server, &disk, 8, 22).unwrap_or_default();
    assert_eq!(
        parts(&split).0,
        "pub fn split(self, separator: string) -> Split"
    );
    for ((line, character), shown) in [
        ((10, 5), "let parts: Split"),
        ((17, 12), "pub fn broken() -> i64"),
        ((17, 23), "fn before() -> i64"),
        ((17, 34), "fn after() -> i64"),
    ] {
        let got = hover(&mut server, &disk, line, character);
        let got = got.unwrap_or_else(|| panic!("no hover at {line}:{character}"));
        assert_eq!(parts(&got).0, shown, "{line}:{character}");
    }
    // A function whose last line is half typed, `println(line.`, with a
    // check error besides: hover, definition and references read it as
    // written, as completion does.
    let typing = format!("{text}{}", include_str!("tests/hover_errors_typing.hd"));
    let disk = Memory::new(&[
        ("src/lib.hd", &typing),
        ("src/other.hd", include_str!("tests/hover_errors_other.hd")),
    ]);
    let mut server = opened(&disk, &typing);
    for (line, character) in [(22, 24), (8, 22)] {
        let got = hover(&mut server, &disk, line, character).unwrap_or_default();
        assert_eq!(
            parts(&got).0,
            "pub fn split(self, separator: string) -> Split",
            "{line}:{character}"
        );
    }
}

/// `cli.lsp.documents`: a line being typed, `p.` at the end of a
/// line, `let m = p.`, `println(p.` and `p.` before another statement,
/// leaves its function whole for every request: hover, definition and
/// references inside it, and completion at the dot.
#[test]
fn a_half_typed_line_leaves_its_function_to_every_request() {
    let head = include_str!("tests/half_typed.hd");
    for form in include_str!("tests/half_typed_forms.hd").split("# ---\n") {
        let text = format!("{head}{form}");
        let disk = Memory::new(&[("src/lib.hd", &text)]);
        let mut server = opened(&disk, &text);
        let split = hover(&mut server, &disk, 8, 24).unwrap_or_default();
        assert_eq!(
            parts(&split).0,
            "pub fn split(self, separator: string) -> Split",
            "{form}"
        );
        let to = definition(&mut server, &disk, 7, 13).map(|(_, at)| (at.line, at.character));
        assert_eq!(to, Some((3, 3)), "{form}");
        assert_eq!(
            references(&mut server, &disk, (3, 3), false),
            [("src/lib.hd".to_owned(), 7, 12)],
            "{form}"
        );
        let dot = text.rfind("p.").expect("a dot") + 2;
        let line = u32::try_from(text[..dot].matches('\n').count()).unwrap();
        let character = u32::try_from(dot - text[..dot].rfind('\n').unwrap() - 1).unwrap();
        assert_eq!(
            complete(&text, line, character),
            [
                ("clone".to_owned(), Some(CompletionItemKind::METHOD)),
                ("x".to_owned(), Some(CompletionItemKind::FIELD)),
            ],
            "{form}"
        );
    }
}

/// A literal's members are those of the type a method call on it sees
/// (`types.literal.local.method`): the default an open literal takes
/// (`usize`, `i32` for a signed one, `f64`), or the type a use before the
/// `.` decided, each offered exactly as the same type written out.
#[test]
fn a_literals_members_are_those_of_the_type_it_settles_on() {
    let text = include_str!("tests/literal_probe.hd");
    let labels = |value: &str, before: &str| -> Vec<String> {
        let source = text.replace("VALUE", value).replace("BEFORE", before);
        complete(&source, 3, 14)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    };
    for (bare, typed, before) in [
        ("3", "usize(3)", "let w = 0"),
        ("+3", "i32(+3)", "let w = 0"),
        ("1.5", "f64(1.5)", "let w = 0"),
        ("3", "u8(3)", "let w: u8 = v"),
    ] {
        let got = labels(bare, before);
        assert!(got.iter().any(|l| l == "to_string"), "{bare}: {got:?}");
        assert_eq!(got, labels(typed, before), "{bare} after {before}");
    }
    assert!(!labels("3", "let w = 0").iter().any(|l| l == "abs"));
    assert!(labels("+3", "let w = 0").iter().any(|l| l == "abs"));
}

/// The items a completion at `(line, character)` of the open `src/lib.hd`
/// offers, with their keys.
fn offered(
    server: &mut Server,
    disk: &Memory,
    line: u32,
    character: u32,
) -> Vec<crate::handlers::completion::Offered> {
    let params: CompletionParams = serde_json::from_value(at(line, character)).unwrap();
    server
        .completion(disk, &params)
        .unwrap()
        .unwrap_or_default()
}

/// The documentation of the item labelled `label` among `items`, as
/// `completionItem/resolve` gives it.
fn resolved(
    server: &mut Server,
    items: &[crate::handlers::completion::Offered],
    label: &str,
) -> Option<String> {
    let o = items.iter().find(|o| o.item.label == label)?;
    match server
        .completion_resolve(o.item.clone(), o.key.as_ref())
        .expect("the documentation's stage")
        .documentation?
    {
        ls_types::Documentation::MarkupContent(m) => Some(m.value),
        ls_types::Documentation::String(s) => Some(s),
    }
}

/// `completionItem/resolve` gives an item the documentation its hover
/// shows, from the declaration its key names: a field, a method of the
/// module, a std method, another module's item and a private struct. A
/// local has none, and a key from an earlier list resolves nothing.
#[test]
fn a_resolved_completion_item_shows_its_hover() {
    let disk = Memory::new(&[("src/lib.hd", COMPLETE), ("src/shapes.hd", SHAPES)]);
    let mut server = opened(&disk, COMPLETE);
    let twice = hover(&mut server, &disk, 13, 15).expect("twice");
    let x = hover(&mut server, &disk, 8, 14).expect("x");
    assert!(x.contains("Across."), "{x}");
    let open = |server: &mut Server, text: &str| {
        server.did_change(
            serde_json::from_value(json!({
                "textDocument": {"uri": "file:///p/src/lib.hd", "version": 2},
                "contentChanges": [{"text": text}]
            }))
            .unwrap(),
        );
    };
    open(
        &mut server,
        &COMPLETE.replace("println(p.twice().to_string())", "println(p.)"),
    );
    let members = offered(&mut server, &disk, 13, 14);
    assert_eq!(resolved(&mut server, &members, "twice"), Some(twice));
    assert_eq!(resolved(&mut server, &members, "x"), Some(x));
    open(
        &mut server,
        &COMPLETE.replace(
            "println(p.twice().to_string())",
            "println(p.x.abs().to_string())",
        ),
    );
    let abs = hover(&mut server, &disk, 13, 19).expect("abs");
    assert!(parts(&abs).0.starts_with("pub fn abs("), "{abs}");
    open(
        &mut server,
        &COMPLETE.replace("println(p.twice().to_string())", "println(p.x.)"),
    );
    let methods = offered(&mut server, &disk, 13, 16);
    assert_eq!(resolved(&mut server, &methods, "abs"), Some(abs));
    open(
        &mut server,
        &COMPLETE.replace("println(p.twice().to_string())", "println(shapes.)"),
    );
    let items = offered(&mut server, &disk, 13, 19);
    let area = resolved(&mut server, &items, "area").unwrap_or_default();
    assert_eq!(
        parts(&area),
        ("pub fn area(side: i64) -> i64", "The area of a square.")
    );
    open(
        &mut server,
        &COMPLETE.replace("println(p.twice().to_string())", "println()"),
    );
    let scope = offered(&mut server, &disk, 13, 12);
    let p = resolved(&mut server, &scope, "P").expect("P");
    assert!(parts(&p).0.starts_with("struct P"), "{p}");
    assert_eq!(resolved(&mut server, &scope, "count"), None);
    // The earlier list's keys are stale once another completion ran.
    assert_eq!(resolved(&mut server, &members, "twice"), None);
}

/// A variant's references: its declaration, a qualified use
/// (`Color.Green(n)`, `Color.Green(2)`) and a contextual one (`.Red` in a
/// pattern and as a value), asked from each of them.
#[test]
fn references_find_a_variants_uses() {
    let text = include_str!("tests/variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    let at = |places: &[(u32, u32)]| -> Vec<(String, u32, u32)> {
        places
            .iter()
            .map(|&(l, c)| ("src/lib.hd".to_owned(), l, c))
            .collect()
    };
    let red = at(&[(1, 4), (6, 9), (10, 5)]);
    for from in [(1, 4), (6, 9), (10, 5)] {
        assert_eq!(
            references(&mut server, &disk, from, true),
            red,
            "Red from {from:?}"
        );
    }
    let green = at(&[(2, 4), (7, 14), (13, 10)]);
    for from in [(2, 4), (7, 14), (13, 10)] {
        assert_eq!(
            references(&mut server, &disk, from, true),
            green,
            "Green from {from:?}"
        );
    }
}

/// A variant of another module's enum: written qualified through its
/// module (`shade.Shade.Light`), through the imported enum
/// (`Shade.Dark`) and in context (`.Light`), each found with its
/// declaration. A payload field's label (`r = 1`) is a use of the field,
/// not of its variant. `Option`'s `.Some`, from std, is found at each
/// use.
#[test]
fn references_find_variants_of_another_module_and_of_std() {
    let user = include_str!("tests/shade_user.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", user),
        ("src/shade.hd", include_str!("tests/shade.hd")),
    ]);
    let mut server = opened(&disk, user);
    let lib = |l, c| ("src/lib.hd".to_owned(), l, c);
    let shade = |l, c| ("src/shade.hd".to_owned(), l, c);
    let light = [lib(4, 16), lib(8, 9), shade(1, 4)];
    for from in [(4, 16), (8, 9)] {
        assert_eq!(
            references(&mut server, &disk, from, true),
            light,
            "{from:?}"
        );
    }
    assert_eq!(
        references(&mut server, &disk, (9, 14), true),
        [lib(9, 14), shade(2, 4)]
    );
    let rgb = [lib(10, 9), lib(13, 10), shade(3, 4)];
    for from in [(10, 9), (13, 10)] {
        assert_eq!(references(&mut server, &disk, from, true), rgb, "{from:?}");
    }
    assert_eq!(
        references(&mut server, &disk, (13, 14), true),
        [lib(13, 14), shade(3, 8)]
    );
    let some = [lib(17, 9), lib(17, 21), lib(18, 18)];
    for from in [(17, 9), (17, 21), (18, 18)] {
        assert_eq!(
            references(&mut server, &disk, from, false),
            some,
            "{from:?}"
        );
    }
    // `Option` is built in (`types.option.decl`): no source declares it.
    assert_eq!(references(&mut server, &disk, (17, 9), true), some);
}

/// Hover and definition on a variant: a contextual `.Red` as a value and
/// in a pattern, `Color.Green(n)` in a pattern and `Color.Green(2)` as a
/// value each show the variant's line and go to its declaration.
#[test]
fn hover_and_definition_find_a_variant() {
    let text = include_str!("tests/variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    for (from, line, shown) in [
        ((10, 5), 1, "Red"),
        ((6, 9), 1, "Red"),
        ((7, 14), 2, "Green(i32)"),
        ((13, 10), 2, "Green(i32)"),
    ] {
        let hovered = hover(&mut server, &disk, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (uri, start) = definition(&mut server, &disk, from.0, from.1).expect("definition");
        assert_eq!(uri, "file:///p/src/lib.hd", "{from:?}");
        assert_eq!((start.line, start.character), (line, 4), "{from:?}");
    }
}

/// Hover and definition on a variant of another module's enum, written
/// qualified, through the imported enum and in context, and on
/// `Option`'s `.Some`, which is built in: a hover and no source to go to.
#[test]
fn hover_and_definition_find_a_variant_of_another_module_and_of_std() {
    let user = include_str!("tests/shade_user.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", user),
        ("src/shade.hd", include_str!("tests/shade.hd")),
    ]);
    let mut server = opened(&disk, user);
    for (from, line, shown) in [
        ((4, 16), 1, "Light"),
        ((8, 9), 1, "Light"),
        ((9, 14), 2, "Dark"),
        ((10, 9), 3, "Rgb(r: i32, g: i32)"),
        ((13, 10), 3, "Rgb(r: i32, g: i32)"),
    ] {
        let hovered = hover(&mut server, &disk, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (uri, start) = definition(&mut server, &disk, from.0, from.1).expect("definition");
        assert_eq!(uri, "file:///p/src/shade.hd", "{from:?}");
        assert_eq!((start.line, start.character), (line, 4), "{from:?}");
    }
    for from in [(17, 9), (17, 21), (18, 18)] {
        let shown = hover(&mut server, &disk, from.0, from.1).expect("hover");
        assert_eq!(parts(&shown).0, "std.core.Option.Some", "{from:?}");
        assert_eq!(
            definition(&mut server, &disk, from.0, from.1),
            None,
            "{from:?}"
        );
    }
}

/// Hover and definition on a variant a sub-pattern tests: in a payload,
/// in each row after the first and in a tuple's elements.
#[test]
fn hover_and_definition_find_a_variant_in_a_sub_pattern() {
    let text = include_str!("tests/nested_variants.hd");
    let disk = Memory::new(&[("src/lib.hd", text)]);
    let mut server = opened(&disk, text);
    for (from, line, shown) in [
        ((6, 15), 1, "Red"),
        ((7, 20), 2, "Green(i32)"),
        ((8, 15), 2, "Green(i32)"),
        ((13, 10), 1, "Red"),
        ((13, 16), 1, "Red"),
        ((14, 13), 2, "Green(i32)"),
    ] {
        let hovered = hover(&mut server, &disk, from.0, from.1);
        let hovered = hovered.unwrap_or_else(|| panic!("no hover at {from:?}"));
        assert_eq!(parts(&hovered).0, shown, "{from:?}");
        let (_, start) = definition(&mut server, &disk, from.0, from.1).expect("definition");
        assert_eq!((start.line, start.character), (line, 4), "{from:?}");
    }
    let shown = hover(&mut server, &disk, 8, 9).expect("hover");
    assert_eq!(parts(&shown).0, "std.core.Option.Some");
}

#[test]
fn marks_follow_the_declared_name_in_hover_and_completion() {
    let text = include_str!("tests/marks.hd");
    let disk = Memory::new(&[
        ("src/lib.hd", text),
        ("src/shapes.hd", include_str!("tests/marks_shapes.hd")),
    ]);
    let mut server = opened(&disk, text);
    let tagged = |items: &[crate::handlers::completion::Offered], label: &str| {
        let entry = items.iter().find(|o| o.item.label == label).expect(label);
        entry.item.tags.as_deref() == Some(&[ls_types::CompletionItemTag::DEPRECATED])
    };
    let members = offered(&mut server, &disk, 15, 18);
    assert!(tagged(&members, "twice"));
    assert!(tagged(&members, "x"));
    assert!(!tagged(&members, "y"));
    let field = resolved(&mut server, &members, "x").expect("field");
    assert!(field.contains("**Deprecated:** read `y`"), "{field}");
    assert_eq!(hover(&mut server, &disk, 11, 13), Some(field));
    let method = hover(&mut server, &disk, 15, 19).expect("method");
    assert!(method.contains("**Deprecated.**"), "{method}");
    let items = offered(&mut server, &disk, 15, 11);
    assert!(tagged(&items, "area"));
    let area = resolved(&mut server, &items, "area").expect("area");
    assert!(area.contains("**Deprecated:** use square"), "{area}");
    assert!(area.contains("The area of a square."), "{area}");
    assert_eq!(hover(&mut server, &disk, 15, 12), Some(area));
    let module = hover(&mut server, &disk, 15, 6).expect("module");
    assert!(module.contains("**Deprecated:** use geometry"), "{module}");
    let scope = offered(&mut server, &disk, 19, 12);
    assert!(tagged(&scope, "old"));
    assert!(tagged(&scope, "shapes"));
    assert!(!tagged(&scope, "Point"));
    assert!(!tagged(&scope, "p"));
    let point = resolved(&mut server, &scope, "Point").expect("Point");
    assert!(
        point.contains("**Experimental:** layout may change"),
        "{point}"
    );
}

#[test]
fn references_reuse_other_names_and_only_reindex_an_edited_module() {
    use hd_cache::{CacheStore, EntryKind};
    for width in [2, 20] {
        let names: Vec<_> = (0..width).map(|i| format!("src/user{i}.hd")).collect();
        let mut files = vec![("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)];
        files.extend(names.iter().map(|name| (name.as_str(), AREA_USER)));
        let disk = Memory::new(&files);
        let session = Session::default();
        let run = |name: &str, text: &str| {
            let mut result = None;
            disk.load("app", &mut |p| {
                result = analysis::references(
                    &session,
                    p.expect("project"),
                    &[("src/user0.hd", text)],
                    "src/lib.hd",
                    u32::try_from(LIB.find(name).expect("name")).expect("fixture offset"),
                )
                .expect("query");
            });
            result.expect("uses")
        };
        let cold = run("area", AREA_USER);
        assert_eq!(cold.places.len(), 2 + 3 * width);
        assert_eq!(cold.counters.miss("uses"), width + 2);
        let sizes: Vec<_> = disk
            .store
            .drain_new()
            .into_iter()
            .filter(|(k, _)| *k == EntryKind::Uses)
            .map(|(k, key)| disk.store.get(k, &key).expect("index").len())
            .collect();
        assert_eq!(sizes.len(), width + 2);
        assert!(sizes.iter().all(|&size| size < 512), "{sizes:?}");
        let other = run("total", AREA_USER);
        assert_eq!(other.places.len(), 1);
        assert_eq!(other.counters.hit("uses"), width + 2);
        assert!(other.counters.modules_checked.is_empty());
        // Same check key, new offsets. Every cached span follows the edit.
        let shifted = run("area", &format!("\n{AREA_USER}"));
        assert_eq!(shifted.counters.miss("uses"), 0);
        let positions = |uses: &analysis::Uses| {
            uses.places
                .iter()
                .filter(|p| p.file.file == "src/user0.hd")
                .map(|p| p.span.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            positions(&shifted),
            positions(&cold).iter().map(|i| i + 1).collect::<Vec<_>>()
        );
        let changed = run("area", &AREA_USER.replace(" * area(3)", ""));
        assert_eq!(changed.places.len(), cold.places.len() - 1);
        assert_eq!(changed.counters.modules_checked, ["app.user0"]);
        assert_eq!(changed.counters.miss("uses"), 1);
        assert_eq!(changed.counters.hit("uses"), width + 1);
    }
}

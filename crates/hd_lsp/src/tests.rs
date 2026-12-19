//! Sessions over an in-memory project: what hover and definition answer,
//! that they read unsaved text, and what a request costs the analysis.

use std::fmt::Write as _;

use hd_cache::MemoryStore;
use hd_driver::ide::Kind;
use hd_driver::{Host, Packages};
use hd_project::MemorySources;
use ls_types::{
    GotoDefinitionParams, GotoDefinitionResponse, HoverContents, HoverParams, Position,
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

const SHAPES: &str = "## The area of a square.\npub fn area(side: i64) -> i64:\n    side * side\n";
const LIB: &str = "use pkg.shapes\n\npub fn total(n: i64) -> i64:\n    let twice = n * 2\n    shapes.area(twice) + twice\n";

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
        shown,
        "```hd\npub fn area(side: i64) -> i64\n```\n\nThe area of a square."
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
            "contentChanges": [{"text": "pub fn total(n: i64) -> string:\n    let label = \"x\"\n    label\n"}]
        }))
        .unwrap(),
    );
    assert_eq!(
        hover(&mut server, &disk, 2, 5).as_deref(),
        Some("```hd\nlet label: string\n```")
    );
}

#[test]
fn a_request_after_an_edit_rechecks_only_the_edited_module() {
    let mut files = vec![("src/lib.hd".to_owned(), String::new())];
    let mut lib = String::new();
    for i in 0..20 {
        let _ = writeln!(lib, "use pkg.m{i}");
        files.push((
            format!("src/m{i}.hd"),
            format!("pub fn f{i}() -> i64:\n    {i}\n"),
        ));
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
    let cold = run("pub fn f3() -> i64:\n    3\n");
    assert_eq!(cold.reference.name, "f3");
    assert_eq!(cold.reference.kind, Kind::Item);
    assert!(
        cold.counters.modules_checked.len() >= 21,
        "{:?}",
        cold.counters.modules_checked
    );
    // Unchanged: nothing is checked again.
    let same = run("pub fn f3() -> i64:\n    3\n");
    assert!(
        same.counters.modules_checked.is_empty(),
        "{:?}",
        same.counters.modules_checked
    );
    // A body edit checks its module alone and builds no interface.
    let warm = run("pub fn f3() -> i64:\n    3 + 0\n");
    assert_eq!(warm.counters.modules_checked, ["app.m3"]);
    assert!(
        warm.counters.ifaces_built.is_empty(),
        "{:?}",
        warm.counters.ifaces_built
    );
}

//! Exercise IR record transformations on bodies emitted by the checker.
use hd_driver::paths::PathTable;
use hd_driver::testing::checked_bodies;
use hd_project::MemorySources;

use hd_base::{PathId, SliceSort};
use hd_driver::*;

/// The bodies of the program `source`, as its module's entry has them.
fn checked_module(source: &str) -> Vec<Vec<u8>> {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(&host, "ir_program", &Packages::default(), &Goal::Analyze);
    assert!(!out.diags.has_errors(), "{}", out.render());
    let module = out
        .modules
        .iter()
        .position(|m| m == "ir_program.main")
        .expect("main module");
    checked_bodies(&out, module).expect("checked program entry")
}

#[test]
fn shared_derivations_emit_only_the_requested_traversal_and_handles() {
    // Total, Eq and FormatWalk all use walk. Count checked bodies before
    // linking can discard an unused build traversal and its directories.
    let bodies = checked_module(include_str!(
        "../cases/structure/a-generated-walk-specializes-and-an-enum-get-keeps-its-check.hd"
    ));
    let paths = PathTable::new();
    let mut methods = Vec::new();
    for bytes in &bodies {
        let item = hd_driver::tir::body::item(bytes, &paths);
        let path = paths.path(item.expect("checker body"));
        if let Some((_, method)) = path.split_once("/Pair.structure ") {
            methods.push(method.to_owned());
        }
    }
    methods.sort_stable();
    assert_eq!(methods, ["handle 0", "handle 0 0", "handle 0 1", "walk"]);
}

/// What the driver reads of a body without its columns, from the bytes that
/// the checker stored: a run that decodes no column has only this.
#[test]
fn a_stored_body_says_what_the_driver_asks_of_it() {
    let bodies = checked_module(include_str!("programs/stored_body.hd"));
    let paths = PathTable::new();
    let mut seen = false;
    for bytes in &bodies {
        let bytes = &bytes[..];
        let item = hd_driver::tir::body::item(bytes, &paths).expect("checker body");
        let body = hd_driver::tir::Body::of(item, bytes).expect("checker body");
        let stored = hd_driver::tir::body::Stored::of(bytes).expect("checker body");
        assert_eq!((body.bytes(), &body.stored()[..]), (bytes, bytes));
        let nodes = body.nodes();
        assert_eq!((nodes.len(), stored.nodes()), (body.len(), Some(nodes)));
        if paths.segment(PathId::from_raw(body.item.raw())) != "counted" {
            continue;
        }
        seen = true;
        assert!(!stored.poisoned && !body.elaborated() && !body.instance());
    }
    assert!(seen);
}

/// What the driver decodes of a body is its names, so passing a body on does
/// not cost its length: four times the statements over the same types give the
/// same bytes before the block, and the block is copied.
#[test]
fn a_body_of_more_statements_gives_the_driver_no_more_to_decode() {
    let decoded = |n: usize| {
        let step = "    total += total * 2\n";
        let source = include_str!("programs/longer_body.hd").replace(step, &step.repeat(n));
        let bodies = checked_module(&source).into_iter();
        let bytes = bodies.max_by_key(Vec::len).expect("a body");
        let block = u32::from_le_bytes(bytes[4..8].try_into().expect("the header"));
        (block, bytes.len())
    };
    let ((names, small), (more, large)) = (decoded(100), decoded(400));
    assert_eq!(names, more);
    assert!(large > 3 * small, "{small} to {large} bytes");
}

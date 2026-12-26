//! Exercise IR record transformations on bodies emitted by the checker.
use hd_driver::testing::{body_index, checked_entry};
use hd_intern::{PathTable, ShardedInterner};
use hd_project::MemorySources;
use hd_types::InternPool;

use hd_base::{PathId, SliceSort};
use hd_driver::*;

fn checked_module(source: &str) -> std::sync::Arc<[u8]> {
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
    checked_entry(&out, module)
        .expect("checked program entry")
        .clone()
}

#[test]
fn shared_derivations_emit_only_the_requested_traversal_and_handles() {
    // Total, Eq and FormatWalk all use walk. Count checked bodies before
    // linking can discard an unused build traversal and its directories.
    let entry = checked_module(include_str!(
        "../all/programs/structure_specialize/source.hd"
    ));
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let mut methods = Vec::new();
    for (_, range) in body_index(&entry).expect("program body index") {
        let (body, _) =
            hd_tir::Body::read(&entry[range], (&pool, &paths, &syms), &[]).expect("checker body");
        let path = paths.display(PathId::from_raw(body.item.raw())).to_string();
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
    let entry = checked_module(
        "pub fn main() -> void $ Console:\n    \
             println(\"${counted([1, 2], 3)}\")\n\
         \n\
         fn counted(items: List[i32], step: i32) -> usize:\n    \
             let mut total = 0\n    \
             let mut add = fn(k: usize) -> usize:\n        \
                 total += k\n        \
                 total + usize(step)\n    \
             let spare = 0\n    \
             _ := spare - 1\n    \
             add(items.len())\n",
    );
    let pool = InternPool::new();
    let paths = PathTable::new();
    let syms = ShardedInterner::default();
    let tables = (&pool, &paths, &syms);
    let mut seen = false;
    for (_, range) in body_index(&entry).expect("program body index") {
        let bytes = &entry[range];
        let (body, _) = hd_tir::Body::read(bytes, tables, &[]).expect("checker body");
        let stored = hd_tir::body::Stored::of(bytes).expect("checker body");
        assert_eq!(body.write(tables).expect("a wire form"), bytes);
        let nodes = body.nodes();
        assert_eq!((nodes.len(), stored.nodes()), (body.len(), Some(nodes)));
        if paths.segment(PathId::from_raw(body.item.raw())) != "counted" {
            continue;
        }
        seen = true;
        assert!(!stored.poisoned && !body.elaborated() && !body.instance());
        let params: Vec<_> = body.params().map(|(_, ty)| ty).collect();
        assert_eq!((params.len(), params[1]), (2, hd_types::Ty::I32));
        assert_eq!(body.ret(), Some(hd_types::Ty::prim(hd_types::Prim::Usize)));
        assert!(params.iter().all(|ty| body.values().contains(ty)));
        // `total`, in a cell, and `step`.
        let captures = body.captures(1).expect("the closure's literal");
        let cells = captures.iter().filter(|c| c.1 == hd_tir::Capture::Cell);
        assert_eq!((captures.len(), cells.count()), (2, 1));
        assert_eq!(body.captures(2), None);
        // `spare - 1`: its type is the default of the literal that `spare` is.
        let names: Vec<_> = (body.fallback())
            .map(|(at, name)| (at, name.map(|s| syms.resolve(s).to_owned())))
            .collect();
        assert!(
            names
                .iter()
                .any(|(_, name)| name.as_deref() == Some("spare"))
        );
        assert_eq!(stored.fallback(), Some(names));
    }
    assert!(seen);
}

/// What the driver decodes of a body is its names, so passing a body on does
/// not cost its length: four times the statements over the same types give the
/// same bytes before the block, and the block is copied.
#[test]
fn a_body_of_more_statements_gives_the_driver_no_more_to_decode() {
    let decoded = |n: usize| {
        let steps = "    total += total * 2\n".repeat(n);
        let entry = checked_module(&format!(
            "pub fn main() -> void $ Console:\n    println(\"${{sum(1)}}\")\n\n\
             fn sum(from: i32) -> i32:\n    let mut total = from\n{steps}    total\n"
        ));
        let largest = body_index(&entry).expect("program body index");
        let largest = largest.into_iter().map(|(_, range)| &entry[range]);
        let bytes = largest.max_by_key(|b| b.len()).expect("a body").to_vec();
        let block = u32::from_le_bytes(bytes[4..8].try_into().expect("the header"));
        (block, bytes.len())
    };
    let ((names, small), (more, large)) = (decoded(100), decoded(400));
    assert_eq!(names, more);
    assert!(large > 3 * small, "{small} to {large} bytes");
}

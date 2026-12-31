//! Exercise IR record transformations on bodies emitted by the checker.
use hd_base::SliceSort;
use hd_driver::testing::checked_bodies;
use hd_driver::*;
use hd_project::MemorySources;

/// Builds `source` through `Goal::Analyze` and returns the output and `main`
/// module index.
fn checked_output(source: &str) -> (Output, usize) {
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
    (out, module)
}

#[test]
fn shared_derivations_emit_only_the_requested_traversal_and_handles() {
    // Total, Eq and FormatWalk all use walk. Count checked bodies before
    // linking can discard an unused build traversal and its directories.
    let (out, module) = checked_output(include_str!(
        "../cases/structure/a-generated-walk-specializes-and-an-enum-get-keeps-its-check.hd"
    ));
    let mut methods = Vec::new();
    for (path, _) in out.bodies(module) {
        if let Some((_, method)) = path.split_once("/Pair.structure ") {
            methods.push(method.to_owned());
        }
    }
    methods.sort_stable();
    assert_eq!(methods, ["handle 0", "handle 0 0", "handle 0 1", "walk"]);
}

/// What a stored body's header says without decoding its columns: its kind,
/// instruction count, and poisoned bit.
#[test]
fn a_stored_body_says_what_the_driver_asks_of_it() {
    let word = |bytes: &[u8], at: usize| -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().expect("u32 word"))
    };
    let (out, module) = checked_output(include_str!("programs/stored_body.hd"));
    let mut seen = false;
    for (path, bytes) in out.bodies(module) {
        let block = 16 + word(bytes, 4) as usize;
        let kind = bytes[block + 1];
        assert!(kind < 7, "invalid body kind {kind}");
        let len = word(bytes, block + 16) as usize;
        let poisoned = word(bytes, block + 28) != 0;
        assert!(
            len > 0 || path.contains("init"),
            "unexpected empty body {path}"
        );
        if path.rsplit('/').next() != Some("counted") {
            continue;
        }
        seen = true;
        assert!(!poisoned);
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
        let (out, module) = checked_output(&source);
        let bodies = checked_bodies(&out, module).expect("checked program entry");
        let bytes = bodies.into_iter().max_by_key(Vec::len).expect("a body");
        let block = u32::from_le_bytes(bytes[4..8].try_into().expect("the header"));
        (block, bytes.len())
    };
    let ((names, small), (more, large)) = (decoded(100), decoded(400));
    assert_eq!(names, more);
    assert!(large > 3 * small, "{small} to {large} bytes");
}

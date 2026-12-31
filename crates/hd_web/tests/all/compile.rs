//! The playground's compile API over real playground examples.

use hd_web::{STATUS_ERRORS, STATUS_OK, Session};

use crate::request;

const EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");

fn example(path: &str) -> String {
    std::fs::read_to_string(format!("{EXAMPLES}/{path}")).expect("example")
}

#[test]
fn an_example_runs_to_wasm() {
    let mut s = Session::new(crate::std_fixture::std().clone());
    let text = example("contracts.hd");
    let r = s.respond(&request(&[("src/main.hd", &text)], "src/main.hd", 0));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert_eq!(&r.wasm[..4], b"\0asm");
}

#[test]
fn a_package_example_runs_to_wasm() {
    let main = example("package/src/main.hd");
    let mmod = example("package/src/models/mod.hd");
    let user = example("package/src/models/user.hd");
    let files = [
        ("src/main.hd", main.as_str()),
        ("src/models/mod.hd", mmod.as_str()),
        ("src/models/user.hd", user.as_str()),
    ];
    let r =
        Session::new(crate::std_fixture::std().clone()).respond(&request(&files, "src/main.hd", 0));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert_eq!(&r.wasm[..4], b"\0asm");
}

#[test]
fn a_file_without_main_runs_as_a_script() {
    let r = Session::new(crate::std_fixture::std().clone()).respond(&request(
        &[("src/main.hd", "println(42)\n")],
        "src/main.hd",
        0,
    ));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert_eq!(&r.wasm[..4], b"\0asm");
}

/// `hd check --format json crates/hd_web/tests/all/broken.hd` reports these
/// codes, lines and columns.
#[test]
fn a_broken_file_reports_what_hd_check_reports() {
    let text = include_str!("broken.hd");
    let r = Session::new(crate::std_fixture::std().clone()).respond(&request(
        &[("broken.hd", text)],
        "broken.hd",
        1,
    ));
    assert_eq!(r.status, STATUS_ERRORS, "{}", r.json);
    assert!(r.wasm.is_empty());
    assert!(
        r.json
            .contains("\"path\":\"broken.hd\",\"code\":\"type-mismatch\"")
            && r.json.contains("\"line\":6,\"column\":5"),
        "{}",
        r.json
    );
    // The end of `totl`, for the editor's underline.
    assert!(
        r.json
            .contains("\"path\":\"broken.hd\",\"code\":\"unknown-name\"")
            && r.json
                .contains("\"line\":9,\"column\":13,\"endLine\":9,\"endColumn\":17"),
        "{}",
        r.json
    );
}

#[test]
fn a_tests_block_lists_its_cases() {
    let r = Session::new(crate::std_fixture::std().clone()).respond(&request(
        &[(
            "src/main.hd",
            include_str!("../../../../website/playground/test/fixtures/testing-report.hd"),
        )],
        "src/main.hd",
        2,
    ));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert_eq!(&r.wasm[..4], b"\0asm");
    let names: Vec<&str> = r
        .json
        .split("\"name\":\"")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    let kinds: Vec<&str> = r
        .json
        .split("\"kind\":\"")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    let pairs: Vec<_> = names.into_iter().zip(kinds).collect();
    assert_eq!(
        pairs,
        [
            ("lowers and joins words", "it"),
            ("keeps one word", "it_each"),
            ("renders a title", "it"),
            ("an empty list has no first item", "it"),
        ]
    );
}

/// Each file directly under `tests/` is a program of its own, as `hd test`
/// builds it (`module.test.integration.program`); the unit-test program
/// leaves them out, and the cases come in file and line order.
#[test]
fn each_integration_test_file_is_its_own_program() {
    let lib = "pub fn add(a: i32, b: i32) -> i32:\n    a + b\n\ntests:\n    it(\"adds\"):\n        pass\n";
    let it = "use pkg.{add}\nuse std.testing.assert_equal\n\nit(\"sums\"):\n    assert_equal(add(1, 2), 3, reason=\"sum\")\n";
    let r = Session::new(crate::std_fixture::std().clone()).respond(&request(
        &[("src/lib.hd", lib), ("tests/b.hd", it), ("tests/a.hd", it)],
        "src/lib.hd",
        2,
    ));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert!(
        r.json.contains("\"programs\":[{\"file\":null,\"size\":")
            && r.json.contains("{\"file\":\"tests/a.hd\",\"size\":")
            && r.json.contains("{\"file\":\"tests/b.hd\",\"size\":"),
        "{}",
        r.json
    );
    let sizes: Vec<usize> = r
        .json
        .split("\"size\":")
        .skip(1)
        .map(|rest| rest[..rest.find('}').unwrap()].parse().unwrap())
        .collect();
    assert_eq!(sizes.len(), 3, "{}", r.json);
    assert_eq!(sizes.iter().sum::<usize>(), r.wasm.len());
    assert_eq!(&r.wasm[..4], b"\0asm");
    assert_eq!(&r.wasm[sizes[0]..sizes[0] + 4], b"\0asm");
    assert_eq!(
        &r.wasm[sizes[0] + sizes[1]..sizes[0] + sizes[1] + 4],
        b"\0asm"
    );
    let idx_lib = r
        .json
        .find("\"program\":0,\"name\":\"adds\",\"file\":\"src/lib.hd\"")
        .unwrap();
    let idx_a = r
        .json
        .find("\"program\":1,\"name\":\"sums\",\"file\":\"tests/a.hd\"")
        .unwrap();
    let idx_b = r
        .json
        .find("\"program\":2,\"name\":\"sums\",\"file\":\"tests/b.hd\"")
        .unwrap();
    assert!(idx_lib < idx_a && idx_a < idx_b, "{}", r.json);
}

#[test]
fn a_body_edit_reuses_the_store() {
    let mut s = Session::new(crate::std_fixture::std().clone());
    let text = example("contracts.hd");
    let cold = s.respond(&request(&[("src/main.hd", &text)], "src/main.hd", 0));
    assert_eq!(cold.status, STATUS_OK, "{}", cold.json);
    assert_eq!(&cold.wasm[..4], b"\0asm");
    let edited = include_str!("inputs/contracts_body_edit.hd");
    assert_ne!(edited, text);
    assert_eq!(
        text.lines()
            .zip(edited.lines())
            .filter(|(a, b)| a != b)
            .count(),
        1,
        "the fixture changes one body line",
    );
    let warm = s.respond(&request(&[("src/main.hd", edited)], "src/main.hd", 0));
    assert_eq!(warm.status, STATUS_OK, "{}", warm.json);
    assert_eq!(&warm.wasm[..4], b"\0asm");
    assert!(
        cold.counters.modules_checked.len() > 1,
        "std is checked cold"
    );
    assert_eq!(warm.counters.modules_checked, ["playground.main"]);
    assert!(
        warm.counters.hit("check") >= 1,
        "std's check entries reused"
    );
}

#[test]
fn the_property_engine_builds_to_wasm() {
    let s = Session::new(crate::std_fixture::std().clone());
    let wasm = s.engine().expect("engine wasm");
    assert_eq!(&wasm[..4], b"\0asm");
}

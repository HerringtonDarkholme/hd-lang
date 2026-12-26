//! Impls declared in a `tests:` block (`names.tests.module-items`): the
//! library build, which compiles no test code (`module.test.code`), never
//! sees them, even from the store a test build just filled. The test build's
//! own checks are stage cases (`tests/cases/tests-block-impls/`).

use hd_diag::Code;
use hd_driver::{Goal, Output, build};
use hd_project::MemorySources;

/// `greet(Clock)` needs `Show for Clock`, which only the block declares.
const MAIN: &str = include_str!("programs/tests_block_impls/main.hd");

fn built(store: &dyn hd_cache::CacheStore, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", MAIN);
    let host = hd_testkit::serial_host(&src, store);
    build(&host, "app", goal)
}

fn tests(store: &dyn hd_cache::CacheStore) -> Output {
    built(
        store,
        &Goal::Tests {
            module: None,
            filter: None,
        },
    )
}

#[test]
fn the_library_build_does_not_see_the_block_impls() {
    let store = crate::warm_store();
    let test_build = tests(&store);
    assert!(test_build.diags.is_empty(), "{}", test_build.render());
    let out = built(
        &store,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    let codes: Vec<Code> = out
        .diags
        .content_order()
        .into_iter()
        .map(|i| out.diags.code[i])
        .collect();
    assert_eq!(codes, [Code::UnsatisfiedTraitBound], "{}", out.render());
    assert!(out.wasm.is_none());
}

#[test]
fn a_library_error_does_not_hide_the_test_scope() {
    let store = crate::warm_store();
    let library = built(
        &store,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(library.diags.has_errors());
    let cold = tests(&store);
    assert!(cold.diags.is_empty(), "{}", cold.render());
    let warm = tests(&store);
    assert!(warm.diags.is_empty(), "{}", warm.render());
    assert_eq!(warm.tests, cold.tests);
    assert_eq!(warm.wasm, cold.wasm);
}

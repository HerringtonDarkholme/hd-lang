//! The shape rules of `tests:` blocks: a file has at most one
//! (`grammar.tests.once`), and a test module or an integration test has none
//! (`module.test.no-tests-block`). Each offending block is one diagnostic;
//! the cases are stage cases (`hd_check/tests/cases/tests-block-shape/`).
//! An edit that adds and removes a second block updates a warm report.

use hd_diag::Code;
use hd_driver::{Goal, Output, build};
use hd_project::MemorySources;

const LIB: &str = "pub fn double(n: i32) -> i32: n * 2\n";
const BLOCK: &str = "tests:\n    it(\"first\"):\n        pass\n";
const SECOND: &str = "\ntests:\n    it(\"second\"):\n        pass\n";

fn analyze(store: &hd_cache::MemoryStore, files: &[(&str, &str)]) -> Output {
    let mut src = MemorySources::default();
    for (path, text) in files {
        src.insert(path, text);
    }
    let host = hd_testkit::serial_host(&src, store);
    build(&host, "app", &Goal::Analyze)
}

fn found(out: &Output) -> Vec<(Code, u32)> {
    out.diags
        .content_order()
        .into_iter()
        .map(|i| (out.diags.code[i], out.diags.primary[i].lo))
        .collect()
}

#[test]
fn editing_a_block_in_and_out_updates_the_report() {
    let store = hd_cache::MemoryStore::default();
    let good = format!("{LIB}{BLOCK}");
    let bad = format!("{LIB}{BLOCK}{SECOND}");
    let out = analyze(&store, &[("src/main.hd", &good)]);
    assert_eq!(found(&out), [], "{}", out.render());
    let out = analyze(&store, &[("src/main.hd", &bad)]);
    let codes: Vec<Code> = found(&out).into_iter().map(|f| f.0).collect();
    assert_eq!(codes, [Code::DuplicateTestsBlock], "{}", out.render());
    let out = analyze(&store, &[("src/main.hd", &good)]);
    assert_eq!(found(&out), [], "{}", out.render());
}

fn check_roles(store: &hd_cache::MemoryStore, lib: &str, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("src/lib.hd", lib);
    src.insert("src/other.hd", SECOND);
    let host = hd_testkit::serial_host(&src, store);
    build(&host, "app", goal)
}

#[test]
fn a_library_without_a_tests_block_is_checked_once_in_either_order() {
    use hd_cache::{CacheStore, EntryKind};
    let tests = Goal::Tests {
        module: None,
        filter: None,
    };
    for (first, second) in [(&Goal::Analyze, &tests), (&tests, &Goal::Analyze)] {
        let store = hd_cache::MemoryStore::default();
        let cold = check_roles(&store, LIB, first);
        let warm = check_roles(&store, LIB, second);
        let separate = hd_cache::MemoryStore::default();
        let fresh = check_roles(&separate, LIB, second);
        assert!(!cold.diags.has_errors(), "{}", cold.render());
        assert!(!warm.diags.has_errors(), "{}", warm.render());
        let key = cold.counters.check_keys["app"];
        assert_eq!(warm.counters.check_keys["app"], key);
        assert!(!warm.counters.modules_checked.iter().any(|m| m == "app"));
        let entry = store.get(EntryKind::Check, &key).expect("library entry");
        assert_eq!(
            separate.get(EntryKind::Check, &key).as_deref(),
            Some(entry.as_ref())
        );
        assert_eq!(warm.wasm, fresh.wasm);
        assert_eq!(warm.tests, fresh.tests);
        assert_eq!(warm.render(), fresh.render());

        let edited = format!("{LIB}{BLOCK}");
        let plain = check_roles(&store, &edited, &Goal::Analyze);
        let changed = check_roles(&store, &edited, &tests);
        assert_ne!(
            plain.counters.check_keys["app"],
            changed.counters.check_keys["app"]
        );
        assert!(changed.counters.modules_checked.iter().any(|m| m == "app"));
        assert_eq!(changed.tests.len(), 2);
    }
}

#[test]
fn a_shared_library_diagnostic_keeps_its_anchors_after_a_comment_edit() {
    let store = hd_cache::MemoryStore::default();
    let bad = LIB.replace("n * 2", "n + unknown");
    let cold = check_roles(&store, &bad, &Goal::Analyze);
    assert!(cold.diags.has_errors());
    let edited = format!("# shift\n{bad}");
    let warm = check_roles(&store, &edited, &Goal::CheckTests);
    let fresh = check_roles(
        &hd_cache::MemoryStore::default(),
        &edited,
        &Goal::CheckTests,
    );
    assert!(!warm.counters.modules_checked.iter().any(|m| m == "app"));
    assert_eq!(warm.render(), fresh.render());
    assert_eq!(found(&warm), found(&fresh));
    assert_ne!(found(&warm), found(&cold));
}

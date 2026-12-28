//! `Packages::reuse` (#1423): a later build takes each unit interface an
//! earlier build of the caller left, instead of reading and decoding its
//! row again, and builds what a build without it builds. A unit whose key
//! moved is built as usual. No command gives what a build without it would, so
//! these stay here; what a command makes once is
//! `hd_command/tests/command/tests/reuse_ifaces.hd`.

use hd_cache::{CacheStore, MemoryStore};
use hd_driver::{Goal, Output, Packages, Reuse, build_packages};
use hd_project::MemorySources;

fn build(main: &str, store: &dyn CacheStore, goal: &Goal, reuse: Option<&Reuse>) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", main);
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
        reuse,
        ..Packages::default()
    };
    build_packages(&host, "app", &packages, goal)
}

fn program() -> Goal {
    Goal::Program {
        entry: "main".to_owned(),
    }
}

const MAIN: &str = include_str!("../../../hd_command/tests/command/programs/reuse_ifaces/main.hd");

#[test]
fn a_program_build_takes_the_interfaces_its_check_build_left() {
    let store = MemoryStore::default();
    let reuse = Reuse::default();
    let check = build(MAIN, &store, &Goal::CheckTests, Some(&reuse));
    assert!(!check.diags.has_errors(), "{}", check.render());
    let reused = build(MAIN, &store, &program(), Some(&reuse));
    let separate = MemoryStore::default();
    let fresh = build(MAIN, &separate, &program(), None);
    assert!(fresh.wasm.is_some(), "{}", fresh.render());
    assert_eq!(reused.wasm, fresh.wasm);
    assert_eq!(reused.render(), fresh.render());
    // The check's rows are test-role records, which a program build does
    // not read: without the reuse, it builds every interface.
    assert!(reused.counters.ifaces_built.is_empty());
    assert!(!fresh.counters.ifaces_built.is_empty());
    assert!(fresh.counters.computed("HeaderCheck") > 0);
    assert_eq!(reused.counters.computed("HeaderCheck"), 0);
    // A later command must see the full program-role record even though
    // the reused build took its interfaces from the test role.
    let warm = build(MAIN, &store, &program(), None);
    assert!(warm.counters.ifaces_built.is_empty());
    assert_eq!(warm.wasm, fresh.wasm);
}

#[test]
fn a_unit_whose_key_moved_is_read_again() {
    let store = MemoryStore::default();
    let reuse = Reuse::default();
    build(MAIN, &store, &Goal::CheckTests, Some(&reuse));
    let edited = MAIN.replace("-> i32:\n    41", "-> i64:\n    41");
    let reused = build(&edited, &store, &program(), Some(&reuse));
    let fresh = build(&edited, &MemoryStore::default(), &program(), None);
    assert!(fresh.wasm.is_some(), "{}", fresh.render());
    assert_eq!(reused.wasm, fresh.wasm);
    // The edited module's unit alone: std's interfaces are taken.
    assert_eq!(reused.counters.ifaces_built, ["app.main"]);
}

#[test]
fn a_reused_interface_reports_its_header_findings_again() {
    let text = include_str!("programs/reuse_ifaces/header_findings.hd");
    let store = hd_testkit::warm_std_store();
    let reuse = Reuse::default();
    let check = build(text, &store, &Goal::CheckTests, Some(&reuse));
    assert!(check.diags.has_errors(), "{}", check.render());
    let reused = build(text, &store, &program(), Some(&reuse));
    let fresh = build(text, &store, &program(), None);
    assert!(reused.counters.ifaces_built.is_empty());
    assert_eq!(reused.render(), fresh.render());
    assert!(reused.diags.has_errors());
}

/// Across changing REPL source sets, only the package interfaces carry
/// over. A build without shared interners must emit the same linked input.
#[test]
fn session_interface_reuse_preserves_linked_inputs() -> Result<(), String> {
    let store = crate::warm_store();
    let mut src = MemorySources::named("repl-reuse");
    let mut session = hd_driver::Session::linked();
    let reuse = Reuse::default();
    for input in 1..=12 {
        let text = if input % 2 == 1 {
            format!("w{input} := +{input}\n")
        } else {
            format!("w{} + 1\n", input - 1)
        };
        src.insert(&hd_project::repl_file(input), &text);
        let host = hd_testkit::serial_host(&src, &store);
        let build_input = |reuse| {
            build_packages(
                &host,
                "app",
                &Packages {
                    session: Some(&session),
                    inputs_from: Some(input),
                    reuse,
                    ..Packages::default()
                },
                &Goal::ReplInput { input },
            )
        };
        let kept = build_input(Some(&reuse));
        assert!(kept.wasm.is_some(), "{}", kept.render());
        if input > 1 {
            let fresh = build_input(None);
            assert_eq!(kept.render(), fresh.render());
            assert!(kept.wasm == fresh.wasm, "input {input}");
        }
        session.add(kept.session_added.ok_or("missing linked input")?);
    }
    Ok(())
}

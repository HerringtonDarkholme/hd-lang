//! What a run that lints (`Packages::lints`) finds, keeps and reads again.
//! The findings of each rule are hd's own tests (`selfhost/src/lint`).

use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, LAYOUT_VERSION, MemoryStore, encode_entry};
use hd_diag::Code;
use hd_driver::{Dependency, Executor, Goal, Host, Output, Packages, build_packages};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

const NEVER_MUTATED: &str = include_str!("../programs/lints/never_mutated.hd");

fn lint_in(host: &Host<'_>, packages: Packages<'_>) -> Output {
    let packages = Packages {
        lints: true,
        ..packages
    };
    build_packages(host, "app", &packages, &Goal::Analyze)
}

fn lint(store: &dyn CacheStore, files: &[(&str, &str)]) -> Output {
    let mut sources = MemorySources::default();
    for (path, text) in files {
        sources.insert(path, text);
    }
    lint_in(
        &hd_testkit::serial_host(&sources, store),
        Packages::default(),
    )
}

/// The first `dbg` of a fetched package is a finding, which its stored checks
/// give: linting checks no body of it again.
#[test]
fn a_fetched_dbg_is_found_without_a_check_of_its_package() {
    let mut root = MemorySources::default();
    root.insert(
        "src/main.hd",
        include_str!("../programs/lints/dependency_user.hd"),
    );
    // A named set keeps a last-run record, so the lint runs take the
    // dependency's `dbg` references from its row.
    let mut money = MemorySources::named("/w/money");
    money.insert(
        "src/lib.hd",
        include_str!("../programs/lints/dependency_money.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&root, &store);
    let packages = || Packages {
        requires: vec![("money".to_owned(), 1)],
        deps: vec![Dependency {
            name: "money".to_owned(),
            identity: "/w/money".to_owned(),
            sources: &money,
            requires: Vec::new(),
            fetched: true,
        }],
        ..Packages::default()
    };
    let checked = build_packages(&host, "app", &packages(), &Goal::Analyze);
    assert!(checked.diags.is_empty(), "{}", checked.render());
    assert!(checked.analysis_diags.is_empty());
    for _ in 0..2 {
        let out = lint_in(&host, packages());
        assert!(out.diags.is_empty(), "{}", out.render());
        let found = &out.analysis_diags;
        let at = (found.code.iter()).position(|code| *code == Code::DbgInDependency);
        let at = at.expect("the finding");
        let span = found.primary[at];
        let text = &out.texts[span.file.idx()][span.lo as usize..span.hi as usize];
        assert!(text.starts_with("dbg("), "{text}");
        let checked = &out.counters.modules_checked;
        assert!(
            !checked.iter().any(|m| m.starts_with("money")),
            "{checked:?}"
        );
    }
}

/// Neither a check nor a run that lints makes the index that an editor's
/// search reads.
#[test]
fn a_check_and_a_lint_leave_the_references_index_cold() {
    let files = [
        (
            "src/api.hd",
            include_str!("../programs/lints/marked_api.hd"),
        ),
        (
            "src/lib.hd",
            include_str!("../programs/lints/marked_calls.hd"),
        ),
    ];
    let store = MemoryStore::default();
    let out = lint(&store, &files);
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert_eq!(out.analysis_diags.code, [Code::Deprecated]);
    assert_eq!(out.counters.hit("uses") + out.counters.miss("uses"), 0);
    assert!((store.drain_new().iter()).all(|(kind, _)| *kind != EntryKind::Uses));
}

/// Of `n` aliases of a registered binding and `n - 1` fresh ones, only the
/// fresh ones own a value that no `using` registers.
#[test]
fn an_alias_of_a_registered_binding_owns_nothing_unbound() {
    for n in [20, 200] {
        let source = hd_testkit::programs::disposable_aliases(n);
        let out = lint(&MemoryStore::default(), &[("main.hd", &source)]);
        assert!(!out.diags.has_errors(), "{}", out.render());
        let codes = out.analysis_diags.code.iter();
        let unbound = codes.filter(|code| **code == Code::UnboundDisposable);
        assert_eq!(unbound.count(), n - 1);
    }
}

/// A stored finding is at its code line, so a comment above moves it.
#[test]
fn stored_findings_follow_the_lines_that_a_comment_moves() {
    let store = MemoryStore::default();
    let cold = lint(&store, &[("main.hd", NEVER_MUTATED)]);
    assert_eq!(cold.analysis_diags.code, [Code::RedundantLetMut]);
    assert_eq!(cold.counters.miss("lint"), 1);
    let prefix = "# inserted comment\n\n";
    let shifted = format!("{prefix}{NEVER_MUTATED}");
    let warm = lint(&store, &[("main.hd", &shifted)]);
    assert!(warm.counters.modules_checked.is_empty());
    assert_eq!(warm.counters.hit("lint"), 1);
    let by = u32::try_from(prefix.len()).unwrap();
    let [before, after] = [&cold, &warm].map(|out| &out.analysis_diags);
    assert_eq!(after.primary[0].lo, before.primary[0].lo + by);
    assert_eq!(after.primary[0].hi, before.primary[0].hi + by);
    assert_eq!(after.edits.len(), before.edits.len());
    assert_eq!(after.edits[0].span.lo, before.edits[0].span.lo + by);
    assert_eq!(after.text, before.text);
}

/// An entry that another toolchain wrote is not one of this.
#[test]
fn findings_of_another_toolchain_are_a_miss() {
    let store = MemoryStore::default();
    let files = [("main.hd", NEVER_MUTATED)];
    let _ = lint(&store, &files);
    let written = store.drain_new();
    let entry = written.iter().find(|(kind, _)| *kind == EntryKind::Lint);
    let key = entry.expect("a findings entry").1;
    let foreign = encode_entry(
        EntryKind::Lint,
        LAYOUT_VERSION,
        key,
        Hash128(1),
        0,
        &[(0, 0, &[])],
    );
    store.put(EntryKind::Lint, &key, &foreign);
    let out = lint(&store, &files);
    assert_eq!(out.analysis_diags.code, [Code::RedundantLetMut]);
    assert_eq!(out.counters.miss("lint"), 1);
    assert_eq!(out.counters.modules_checked, ["app.main"]);
}

/// The linter runs in a module's check, so an edit lints its module alone,
/// and a run that does not lint has the check that one that does stored.
#[test]
fn an_edit_lints_its_module_and_a_check_takes_what_a_lint_stored() {
    let store = MemoryStore::default();
    let edited = format!("{NEVER_MUTATED}\nfn more() -> void: pass\n");
    let run = |b: &str| lint(&store, &[("a.hd", NEVER_MUTATED), ("b.hd", b)]);
    assert_eq!(run(NEVER_MUTATED).analysis_diags.len(), 2);
    let warm = run(NEVER_MUTATED);
    assert!(warm.counters.modules_checked.is_empty());
    assert_eq!(warm.counters.hit("lint"), 2);
    let changed = run(&edited);
    assert_eq!(changed.analysis_diags.len(), 2);
    assert_eq!(changed.counters.hit("lint"), 1);
    assert_eq!(changed.counters.miss("lint"), 1);
    assert_eq!(changed.counters.modules_checked, ["app.b"]);

    let mut sources = MemorySources::default();
    sources.insert("a.hd", NEVER_MUTATED);
    sources.insert("b.hd", &edited);
    let host = hd_testkit::serial_host(&sources, &store);
    let plain = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
    assert!(plain.analysis_diags.is_empty());
    assert!(plain.counters.modules_checked.is_empty());
    assert_eq!(plain.counters.hit("lint") + plain.counters.miss("lint"), 0);
}

/// A module with an error is not linted, and a run with one reports no
/// finding.
#[test]
fn an_error_leaves_no_findings() {
    let files = [
        ("a.hd", NEVER_MUTATED),
        ("b.hd", include_str!("../programs/lints/missing_name.hd")),
    ];
    let out = lint(&MemoryStore::default(), &files);
    assert!(out.diags.has_errors());
    assert!(out.analysis_diags.is_empty());
}

/// The findings are in the order of the files, on any number of threads.
#[test]
fn findings_are_in_the_order_of_the_files() {
    let build = |executor| {
        let mut sources = MemorySources::default();
        for name in ["c.hd", "b.hd", "a.hd"] {
            sources.insert(name, NEVER_MUTATED);
        }
        let store = MemoryStore::default();
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        let out = lint_in(&host, Packages::default());
        let files = out.analysis_diags.primary.iter().map(|s| s.file.raw());
        files.collect::<Vec<_>>()
    };
    let serial = build(Executor::Serial(SerialOrder::Priority));
    assert_eq!(serial.len(), 3);
    assert!(serial.is_sorted());
    assert_eq!(serial, build(Executor::Pool(4)));
}

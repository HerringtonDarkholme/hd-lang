//! What a run that lints (`Packages::lints`) finds, keeps and reads again.
//! The findings of each rule are hd's own tests (`selfhost/src/lint`).

use hd_base::diag::Code;
use hd_base::{Hash128, SliceSort as _};
use hd_cache::{CacheStore, EntryKind, LAYOUT_VERSION, MemoryStore, encode_entry};
use hd_driver::sched::SerialOrder;
use hd_driver::{Dependency, Executor, Goal, Host, Output, Packages, build_packages};
use hd_project::MemorySources;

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

/// The same for a package that has no error.
fn clean(host: &Host<'_>, packages: Packages<'_>) -> Output {
    let out = lint_in(host, packages);
    assert!(!out.diags.has_errors(), "{}", out.render());
    out
}

/// The files the findings are in, sorted.
fn files(out: &Output) -> Vec<&str> {
    let spans = &out.analysis_diags.primary;
    let mut files: Vec<_> = spans.iter().map(|s| &*out.files[s.file.idx()]).collect();
    files.sort_stable();
    files
}

/// Each family of checked facts is found once in a body, with an inferred
/// result too and on several threads, and a warm run finds what the cold
/// one did.
#[test]
fn a_body_is_linted_once_inferred_parallel_or_warm() {
    let source = hd_testkit::programs::linted_bodies(64);
    let mut sources = MemorySources::default();
    sources.insert("main.hd", &source);
    for executor in [Executor::Serial(SerialOrder::Priority), Executor::Pool(4)] {
        let store = MemoryStore::default();
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        let mut found = Vec::new();
        for _ in 0..2 {
            let mut out = clean(&host, Packages::default());
            let count = |code| (out.analysis_diags.code.iter().filter(|&&c| c == code)).count();
            assert_eq!(count(Code::UnusedLocalBinding), 65, "{executor:?}");
            assert_eq!(count(Code::RedundantLetMut), 64, "{executor:?}");
            assert_eq!(count(Code::UnsignedComparisonAlways), 65, "{executor:?}");
            assert_eq!(count(Code::VariantBindingNameMismatch), 128, "{executor:?}");
            out.show_findings();
            found.push(hd_driver::diagnostics::encode(&out.reports));
        }
        assert_eq!(found[0], found[1]);
        let plain = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
        assert!(plain.analysis_diags.is_empty());
        assert!(plain.counters.modules_checked.is_empty(), "it stays warm");
    }
}

/// A run of one file lints the root modules it reaches, and no module of a
/// dependency.
#[test]
fn a_run_lints_the_root_modules_it_reaches_and_no_dependency() {
    let annotated = include_str!("../programs/linter/closure/helper.hd");
    let mut sources = MemorySources::default();
    sources.insert(
        "src/main.hd",
        include_str!("../programs/linter/closure/main.hd"),
    );
    sources.insert("src/helper.hd", annotated);
    sources.insert("src/unreached.hd", annotated);
    let mut remote = MemorySources::default();
    remote.insert("src/lib.hd", annotated);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    for selected in [true, false, true] {
        let packages = Packages {
            check_roots: selected.then(|| vec!["src/main.hd".to_owned()]),
            requires: vec![("remote".to_owned(), 1)],
            deps: vec![Dependency {
                name: "remote".to_owned(),
                identity: "local-remote".to_owned(),
                sources: &remote,
                requires: vec![],
                fetched: false,
            }],
            ..Packages::default()
        };
        let out = clean(&host, packages);
        let all = ["src/helper.hd", "src/unreached.hd"];
        assert_eq!(files(&out), if selected { &all[..1] } else { &all });
    }
}

/// The derives of a type include those of its unit's other modules, which
/// a run may take from the cache.
#[test]
fn a_derivation_block_is_held_against_a_sibling_modules_derives() {
    let mut sources = MemorySources::default();
    sources.insert(
        "src/lib.hd",
        include_str!("../../../../spec/conformance/cli/lint-derivation-advice/src/drift_derive.hd"),
    );
    sources.insert(
        "src/helper.hd",
        include_str!("../programs/linter/derived_other.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let packages = || Packages {
        check_roots: Some(vec!["src/lib.hd".to_owned()]),
        ..Packages::default()
    };
    let plain = build_packages(&host, "app", &packages(), &Goal::Analyze);
    assert!(plain.diags.is_empty(), "{}", plain.render());
    for _ in 0..2 {
        let out = clean(&host, packages());
        let found = &out.analysis_diags;
        assert_eq!(found.code, [Code::DerivationLineDrift]);
        assert_eq!(
            found.get_text(found.message[0]),
            "`Probe` configures member lines for `Session` that its `@derive(Echo)` does not"
        );
    }
}

/// The derive list's quoted form names the trait too.
#[test]
fn a_quoted_clone_is_the_deprecated_derive() {
    let mut sources = MemorySources::default();
    sources.insert(
        "main.hd",
        include_str!("../programs/linter/quoted_clone.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = clean(&host, Packages::default());
    assert_eq!(out.analysis_diags.code, [Code::DeprecatedDeriveClone]);
}

/// A public `main` is advice in the root package's modules that no
/// executable names, and never in a fetched package.
#[test]
fn a_public_main_is_advice_by_the_runs_scope_and_entries() {
    let mut sources = MemorySources::default();
    let helper = include_str!("../programs/linter/modules/helper.hd");
    sources.insert(
        "src/main.hd",
        include_str!("../programs/linter/modules/main.hd"),
    );
    sources.insert("src/helper.hd", helper);
    sources.insert("src/unreached.hd", "pub fn main() -> void: pass\n");
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let whole = clean(&host, Packages::default());
    assert_eq!(files(&whole), ["src/helper.hd", "src/unreached.hd"]);
    let selected = Packages {
        check_roots: Some(vec!["src/main.hd".to_owned()]),
        ..Packages::default()
    };
    assert_eq!(files(&clean(&host, selected)), ["src/helper.hd"]);
    let named = Packages {
        entries: vec!["main".to_owned(), "unreached".to_owned()],
        ..Packages::default()
    };
    assert_eq!(files(&clean(&host, named)), ["src/helper.hd"]);

    sources.insert(
        "src/main.hd",
        include_str!("../programs/linter/fetched/main.hd"),
    );
    let mut dependency = MemorySources::default();
    dependency.insert(
        "src/lib.hd",
        include_str!("../programs/linter/fetched/lib.hd"),
    );
    let packages = Packages {
        requires: vec![("util".to_owned(), 1)],
        deps: vec![Dependency {
            name: "util".to_owned(),
            identity: "example/util@1".to_owned(),
            sources: &dependency,
            requires: vec![],
            fetched: true,
        }],
        ..Packages::default()
    };
    let host = hd_testkit::serial_host(&sources, &store);
    let out = clean(&host, packages);
    assert_eq!(files(&out), ["src/helper.hd", "src/unreached.hd"]);
}

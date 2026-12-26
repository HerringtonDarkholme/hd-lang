//! The linter over the driver's facts: what a rule's own hd test, which
//! writes its facts by hand, cannot see. The rules' messages and fixes are
//! in the `cli/lint-*` cases.

use hd_base::SliceSort as _;
use hd_cache::MemoryStore;
use hd_diag::{Code, Severity};
use hd_driver::{
    Dependency, Executor, Goal, Host, Output, Packages, build_packages,
    build_packages_with_analysis,
};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use hd_testkit::CountingStore;

use super::{Level, Linter};

fn linter() -> Linter {
    Linter::new(Vec::new())
}

fn lint(linter: &Linter, host: &Host<'_>, packages: &Packages<'_>) -> Output {
    let out = build_packages_with_analysis(host, "app", packages, &Goal::Analyze, Some(linter));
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
    let (shared, body) = include_str!("tests/programs/linter/bodies.hd")
        .split_once("# body\n")
        .expect("the marker");
    let mut source = shared.to_owned();
    for i in 0..64 {
        source.push_str(&body.replace("f_0", &format!("f_{i}")));
    }
    let mut sources = MemorySources::default();
    sources.insert("main.hd", &source);
    let linter = linter();
    for executor in [Executor::Serial(SerialOrder::Priority), Executor::Pool(4)] {
        let store = MemoryStore::default();
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        let mut found = Vec::new();
        for _ in 0..2 {
            let out = lint(&linter, &host, &Packages::default());
            let count = |code| (out.analysis_diags.code.iter().filter(|&&c| c == code)).count();
            assert_eq!(count(Code::UnusedLocalBinding), 65, "{executor:?}");
            assert_eq!(count(Code::RedundantLetMut), 64, "{executor:?}");
            assert_eq!(count(Code::UnsignedComparisonAlways), 65, "{executor:?}");
            assert_eq!(count(Code::VariantBindingNameMismatch), 128, "{executor:?}");
            found.push(out.analysis_diags.render_json());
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
    let annotated = include_str!("tests/programs/linter/closure/helper.hd");
    let mut sources = MemorySources::default();
    sources.insert(
        "src/main.hd",
        include_str!("tests/programs/linter/closure/main.hd"),
    );
    sources.insert("src/helper.hd", annotated);
    sources.insert("src/unreached.hd", annotated);
    let mut remote = MemorySources::default();
    remote.insert("src/lib.hd", annotated);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let linter = linter();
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
        let out = lint(&linter, &host, &packages);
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
        include_str!("../../../spec/conformance/cli/lint-derivation-advice/src/drift_derive.hd"),
    );
    sources.insert(
        "src/helper.hd",
        include_str!("tests/programs/linter/derived_other.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let packages = Packages {
        check_roots: Some(vec!["src/lib.hd".to_owned()]),
        ..Packages::default()
    };
    let plain = build_packages(&host, "app", &packages, &Goal::Analyze);
    assert!(plain.diags.is_empty(), "{}", plain.render());
    let linter = linter();
    for _ in 0..2 {
        let out = lint(&linter, &host, &packages);
        let found = &out.analysis_diags;
        assert_eq!(found.code, [Code::DerivationLineDrift]);
        assert_eq!(
            found.get_text(found.message[0]),
            "`Probe` configures member lines for `Session` that its `@derive(Echo)` does not"
        );
    }
}

/// The derives of a unit are indexed once for all its modules: twice the
/// modules, each with a derive, are twice the lookups.
#[test]
fn a_units_derives_are_indexed_once_for_its_modules() {
    let ring = include_str!("tests/programs/linter/ring.hd");
    let work = |modules: usize| {
        let mut sources = MemorySources::default();
        for i in 0..modules {
            let next = format!("_{}", (i + 1) % modules);
            let text = ring.replace("_next", &next);
            sources.insert(
                &format!("src/m_{i}.hd"),
                &text.replace("_this", &format!("_{i}")),
            );
        }
        // Less the work of checking alone, which derives too.
        let store = MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &store);
        let packages = Packages::default();
        let count = |run: &dyn Fn() -> Output| {
            let (out, work) = hd_iface::work::count_derive_work(run);
            assert!(!out.diags.has_errors(), "{}", out.render());
            work
        };
        let linter = linter();
        let linted = count(&|| lint(&linter, &host, &packages));
        let plain = MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &plain);
        let checked = count(&|| build_packages(&host, "app", &packages, &Goal::Analyze));
        linted - checked
    };
    let counts = [20, 40, 80].map(work);
    assert!(counts[0] > 0, "{counts:?}");
    for pair in counts.windows(2) {
        assert!(pair[1] <= pair[0] * 21 / 10, "{counts:?}");
    }
}

/// The derive list's quoted form names the trait too.
#[test]
fn a_quoted_clone_is_the_deprecated_derive() {
    let mut sources = MemorySources::default();
    sources.insert(
        "main.hd",
        include_str!("tests/programs/linter/quoted_clone.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = lint(&linter(), &host, &Packages::default());
    assert_eq!(out.analysis_diags.code, [Code::DeprecatedDeriveClone]);
}

/// A public `main` is advice in the root package's modules that no
/// executable names, and never in a fetched package.
#[test]
fn a_public_main_is_advice_by_the_runs_scope_and_entries() {
    let mut sources = MemorySources::default();
    let helper = include_str!("tests/programs/linter/modules/helper.hd");
    sources.insert(
        "src/main.hd",
        include_str!("tests/programs/linter/modules/main.hd"),
    );
    sources.insert("src/helper.hd", helper);
    sources.insert("src/unreached.hd", "pub fn main() -> void: pass\n");
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let linter = linter();
    let whole = lint(&linter, &host, &Packages::default());
    assert_eq!(files(&whole), ["src/helper.hd", "src/unreached.hd"]);
    let selected = Packages {
        check_roots: Some(vec!["src/main.hd".to_owned()]),
        ..Packages::default()
    };
    assert_eq!(files(&lint(&linter, &host, &selected)), ["src/helper.hd"]);
    let named = Packages {
        entries: vec!["main".to_owned(), "unreached".to_owned()],
        ..Packages::default()
    };
    assert_eq!(files(&lint(&linter, &host, &named)), ["src/helper.hd"]);

    sources.insert(
        "src/main.hd",
        include_str!("tests/programs/linter/fetched/main.hd"),
    );
    let mut dependency = MemorySources::default();
    dependency.insert(
        "src/lib.hd",
        include_str!("tests/programs/linter/fetched/lib.hd"),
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
    let out = lint(&linter, &host, &packages);
    assert_eq!(files(&out), ["src/helper.hd", "src/unreached.hd"]);
}

/// Cost Model (#1510): a warm run with nothing changed replays its findings
/// from the stored package result, with as many cache lookups at 1,000
/// modules as at 100, the second for the table of its modules, and starts
/// no linter. It reads bytes in proportion to that table.
#[test]
fn a_warm_run_takes_the_same_lookups_at_ten_times_the_modules() {
    let run = |sources: &MemorySources, store: &CountingStore| {
        store.reset();
        let host = hd_testkit::serial_host(sources, store);
        let out = lint(&linter(), &host, &Packages::default());
        (store.gets(), store.bytes(), out)
    };
    let mut warm = Vec::new();
    for modules in [100, 1_000] {
        let mut sources = MemorySources::named(&format!("lint-warm-{modules}"));
        sources.insert(
            "main.hd",
            include_str!("tests/programs/linter/unread_main.hd"),
        );
        for i in 0..modules {
            sources.insert(
                &format!("m{i}.hd"),
                &format!("pub fn value{i}() -> i32: {i}\n"),
            );
        }
        let store = CountingStore::default();
        let (_, _, cold) = run(&sources, &store);
        assert_eq!(cold.analysis_diags.code, [Code::UnusedLocalBinding]);
        let (gets, bytes, out) = run(&sources, &store);
        assert_eq!(out.counters.hit("package"), 1, "{modules} modules");
        assert_eq!(
            out.analysis_diags.render_json(),
            cold.analysis_diags.render_json()
        );
        warm.push((gets, bytes));
        // An edit misses and is linted again.
        sources.insert(
            "main.hd",
            include_str!("tests/programs/linter/empty_main.hd"),
        );
        let (_, _, edited) = run(&sources, &store);
        assert_eq!(edited.counters.hit("package"), 0);
        assert!(edited.analysis_diags.is_empty());
    }
    let [(gets, bytes), (tenfold_gets, tenfold_bytes)] = warm[..] else {
        unreachable!("two sizes")
    };
    assert_eq!(gets, tenfold_gets, "100 and 1,000 modules");
    let grown = tenfold_bytes - bytes;
    assert!(grown <= 900 * 64, "{grown} bytes for 900 modules");
}

/// The policy's answers come back whole: its levels, what they allow, and
/// the place of a wrong name.
#[test]
fn a_package_policy_puts_the_commands_levels_over_the_manifests() {
    let manifest = |text: &str| hd_testkit::manifest(text).lint;
    let table = manifest("[lint]\ndeny = [\"broken-doc-link\", \"deprecated\"]\n");
    let given = |levels: &[(&str, Level)]| {
        Linter::new(levels.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect())
    };
    let linter = given(&[("broken-doc-link", Level::Allow)]);
    let policy = linter.policy(table.as_ref()).map_err(|e| e.message);
    let policy = policy.expect("a policy");
    assert!(policy.allows_links && !policy.all_allow);
    assert_eq!(linter.links(&policy, &[("Gone", false)]), Ok(vec![None]));

    let linter = given(&[]);
    let policy = linter.policy(table.as_ref()).map_err(|e| e.message);
    let message = "the link `[`Gone`]` is private and not documented".to_owned();
    assert_eq!(
        linter.links(&policy.expect("a policy"), &[("Gone", true)]),
        Ok(vec![Some((Severity::Error, message))])
    );

    let wrong = manifest("[lint]\nallow = \"deprecated\"\n");
    let error = linter.policy(wrong.as_ref()).err().expect("an error");
    assert_eq!(error.line, Some(2));
    assert_eq!(error.message, "`lint.allow` must be a list of strings");
    let error = given(&[("nothing", Level::Warn)]).policy(None).err();
    let error = error.expect("an error");
    assert_eq!(
        (error.line, &*error.message),
        (None, "unknown lint `nothing`")
    );
}

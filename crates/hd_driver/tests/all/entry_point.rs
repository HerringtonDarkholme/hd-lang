//! `module.entry.*`: the entry point of an entry module is validated when
//! the module is checked. A public `main` or `main!` takes no parameters
//! and no generic parameters (`entry-point-parameters`), every key of its
//! requirement row is a host capability trait of the runtime profile
//! (`nonhost-entry-requirement`), and its result implements
//! `std.process.Termination` (`unsatisfied-trait-bound`). Each problem is
//! one error at the name, the offending key or the result type, with no
//! error after it. A function that is not an entry point owes nothing.
//! These tests check that a warm store and a changed entry list keep those
//! checks right.

use hd_cache::CacheStore;
use hd_driver::{Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

/// The `(code, line, column)` of each error, in source order.
fn errors(out: &Output) -> Vec<(&str, usize, usize)> {
    (out.reports.iter())
        .filter(|d| d.is_error())
        .map(|d| {
            (
                d.code.as_ref().unwrap().as_str(),
                d.line.unwrap(),
                d.column.unwrap(),
            )
        })
        .collect()
}

// Caches: the stage cases under `tests/cases/entry-point/` and
// `hd_driver/tests/cases/entry-point/` check each rule once.

#[test]
fn a_warm_cache_reports_the_same_errors() {
    let store = hd_testkit::warm_std_store();
    let mut src = MemorySources::default();
    src.insert("main.hd", include_str!("programs/entry_point/main_i32.hd"));
    let run = |store: &dyn CacheStore| {
        let host = hd_testkit::serial_host(&src, store);
        build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
    };
    let (cold, warm) = (run(&store), run(&store));
    let (cold, warm) = (errors(&cold), errors(&warm));
    assert_eq!(cold, [("unsatisfied-trait-bound", 1, 18)]);
    assert_eq!(warm, cold);
}

#[test]
fn naming_an_executable_changes_the_cached_check() {
    let store = hd_testkit::warm_std_store();
    let mut src = MemorySources::default();
    src.insert("src/lib.hd", include_str!("programs/entry_point/lib.hd"));
    src.insert("src/tool.hd", include_str!("programs/entry_point/tool.hd"));
    let run = |entries: Vec<String>| {
        let host = hd_testkit::serial_host(&src, &store);
        let packages = Packages {
            entries,
            ..Packages::default()
        };
        build_packages(&host, "app", &packages, &Goal::Analyze)
    };
    assert!(errors(&run(Vec::new())).is_empty());
    assert_eq!(errors(&run(vec!["tool".to_owned()])).len(), 1);
    assert!(errors(&run(Vec::new())).is_empty());
}

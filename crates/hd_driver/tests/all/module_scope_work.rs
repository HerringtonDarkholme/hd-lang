//! #2626: a cold build resolves each module's names once over its unit's
//! heads. The interface build's module scope also finds what the uses
//! report, which the unit's `HeaderCheck` takes instead of building the
//! scope again.

use std::fmt::Write as _;

use hd_driver::{Goal, Packages, build_packages};
use hd_project::MemorySources;

/// A package of `m` modules besides `main`, each one `pub fn` and one
/// `struct`, all used by `main`; `m` in each keeps every run cold.
fn package(m: usize) -> MemorySources {
    let mut files = MemorySources::named(&format!("module-scope-work-{m}"));
    let mut main = String::new();
    for i in 0..m {
        let _ = writeln!(main, "use pkg.m{i}.g{i}");
    }
    main.push_str("\npub fn main() -> void $ Console:\n    println(\"${g0(1)}\")\n");
    files.insert("main.hd", &main);
    for i in 0..m {
        let body = format!(
            "pub fn g{i}(a: i64) -> i64:\n    a + {i} * {m}\n\nstruct S{i}:\n    x{m}: i64\n"
        );
        files.insert(&format!("m{i}.hd"), &body);
    }
    files
}

/// The module scopes a cold `hd check` of `m` modules builds over their
/// units' heads, with std warm.
fn scope_builds(m: usize) -> u64 {
    let files = package(m);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&files, &*store);
    let (out, builds) = hd_resolve::work::count_scope_builds(|| {
        build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
    });
    assert!(out.diags.is_empty(), "{m} modules: {}", out.render());
    builds
}

#[test]
fn a_cold_check_builds_each_module_scope_once() {
    // Warms std, which a shared store may not hold yet.
    scope_builds(1);
    let (small, large) = (scope_builds(100), scope_builds(400));
    assert_eq!(
        large - small,
        300,
        "module scopes built for 100 and 400 modules: {small} and {large}"
    );
}

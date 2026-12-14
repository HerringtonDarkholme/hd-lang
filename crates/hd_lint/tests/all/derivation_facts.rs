use hd_base::SliceSort as _;
use hd_cache::MemoryStore;
use hd_diag::{Code, Severity};
use hd_driver::{Executor, Goal, Host, Packages, build_packages, build_packages_with_analysis};
use hd_lint::{ANALYZER, Level, Policy};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

/// An unread user value before a derivation block: one `unused-derivation-fact`.
const BLOCK_DECORATOR: &str = include_str!("programs/block_decorator.hd");

/// An unread standard value before a derivation block: one `unused-derivation-fact`.
const BLOCK_DECORATOR_STD: &str = include_str!("programs/block_decorator_std.hd");

#[test]
fn warm_interface_and_check_hits_do_not_lose_or_cache_derivation_findings() {
    let source = BLOCK_DECORATOR;
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let store = MemoryStore::default();
    for executor in [Executor::Serial(SerialOrder::Priority), Executor::Pool(4)] {
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        for analyze in [false, true, true, false] {
            let out = if analyze {
                build_packages_with_analysis(
                    &host,
                    "app",
                    &Packages::default(),
                    &Goal::Analyze,
                    Some(&ANALYZER),
                )
            } else {
                build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
            };
            assert!(out.diags.is_empty(), "{}", out.render());
            let findings = Policy::default().apply(&out.analysis_diags);
            if analyze {
                assert_eq!(findings.code, [Code::UnusedDerivationFact]);
            } else {
                assert!(findings.is_empty());
            }
        }
        let out = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
        assert!(
            out.counters.modules_checked.is_empty(),
            "following ordinary check stays warm"
        );
    }
}

#[test]
fn selected_file_closure_collects_root_modules_but_not_dependencies_or_unreached_files() {
    let annotated = BLOCK_DECORATOR_STD;
    let annotated = format!("{annotated}\npub fn value() -> i32:\n    +1\n");
    let mut sources = MemorySources::default();
    sources.insert("src/main.hd", include_str!("programs/closure/main.hd"));
    sources.insert("src/helper.hd", &annotated);
    sources.insert("src/unreached.hd", &annotated);
    let mut remote = MemorySources::default();
    remote.insert("src/lib.hd", &annotated);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    for selected in [true, false, true] {
        let out = build_packages_with_analysis(
            &host,
            "app",
            &Packages {
                check_roots: selected.then(|| vec!["src/main.hd".to_owned()]),
                requires: vec![("remote".to_owned(), 1)],
                deps: vec![hd_driver::Dependency {
                    name: "remote".to_owned(),
                    identity: "local-remote".to_owned(),
                    sources: &remote,
                    requires: vec![],
                    fetched: false,
                }],
                ..Packages::default()
            },
            &Goal::Analyze,
            Some(&ANALYZER),
        );
        assert!(out.diags.is_empty(), "{}", out.render());
        let findings = Policy::default().apply(&out.analysis_diags);
        let mut files: Vec<_> = findings
            .primary
            .iter()
            .map(|s| out.files[s.file.idx()].as_str())
            .collect();
        files.sort_stable();
        assert_eq!(
            files,
            if selected {
                vec!["src/helper.hd"]
            } else {
                vec!["src/helper.hd", "src/unreached.hd"]
            }
        );
    }
}

#[test]
fn cached_unit_facts_include_sibling_derive_identities() {
    let original =
        include_str!("../../../../spec/conformance/cli/lint-derivation-advice/src/drift_derive.hd");
    let mut sources = MemorySources::default();
    sources.insert("src/lib.hd", original);
    sources.insert("src/helper.hd", include_str!("programs/derived_other.hd"));
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    for analyze in [false, true, true] {
        let packages = Packages {
            check_roots: Some(vec!["src/lib.hd".to_owned()]),
            ..Packages::default()
        };
        let out = if analyze {
            build_packages_with_analysis(&host, "app", &packages, &Goal::Analyze, Some(&ANALYZER))
        } else {
            build_packages(&host, "app", &packages, &Goal::Analyze)
        };
        assert!(out.diags.is_empty(), "{}", out.render());
        assert!(
            !out.counters
                .modules_checked
                .iter()
                .any(|name| name.ends_with(".helper"))
        );
        let findings = Policy::default().apply(&out.analysis_diags);
        if analyze {
            assert_eq!(findings.code, [Code::DerivationLineDrift]);
            assert_eq!(
                findings.get_text(findings.message[0]),
                "`Probe` configures member lines for `Session` that its `@derive(Echo)` does not"
            );
        } else {
            assert!(findings.is_empty());
        }
    }
}

#[test]
fn registered_module_and_derivation_findings_share_warm_checks() {
    let annotated = BLOCK_DECORATOR;
    let source = format!("{annotated}\npub fn main() -> void: pass\n");
    let mut sources = MemorySources::default();
    sources.insert("src/helper.hd", &source);
    for executor in [Executor::Serial(SerialOrder::Priority), Executor::Pool(4)] {
        let store = MemoryStore::default();
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        for analyze in [false, true, true, false] {
            let out = if analyze {
                build_packages_with_analysis(
                    &host,
                    "app",
                    &Packages::default(),
                    &Goal::Analyze,
                    Some(&ANALYZER),
                )
            } else {
                build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
            };
            assert!(out.diags.is_empty(), "{}", out.render());
            let findings = Policy::default().apply(&out.analysis_diags);
            if analyze {
                assert_eq!(
                    findings.code,
                    [Code::UnselectedMain, Code::UnusedDerivationFact]
                );
                let mut policy = Policy::default();
                policy
                    .set(Code::UnselectedMain.as_str(), Level::Allow)
                    .unwrap();
                policy
                    .set(Code::UnusedDerivationFact.as_str(), Level::Deny)
                    .unwrap();
                let selected = policy.apply(&out.analysis_diags);
                assert_eq!(selected.code, [Code::UnusedDerivationFact]);
                assert_eq!(selected.severity, [Severity::Error]);
            } else {
                assert!(findings.is_empty());
            }
        }
    }
}

#[test]
fn automatic_clone_fix_preserves_neighboring_derives_on_cold_and_warm_hits() {
    let record = include_str!("programs/derived_other.hd")
        .split_once('\n')
        .unwrap()
        .1;
    for (args, retained) in [
        ("Clone", ""),
        ("Clone, Debug", "@derive(Debug)\n"),
        ("Debug, Clone, Eq", "@derive(Debug, Eq)\n"),
        ("Debug, Clone", "@derive(Debug)\n"),
        ("Debug, Clone,", "@derive(Debug,)\n"),
    ] {
        let source = format!("@derive({args})\n{record}");
        let mut sources = MemorySources::default();
        sources.insert("main.hd", &source);
        let store = MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &store);
        for warm in [false, true] {
            let out = build_packages_with_analysis(
                &host,
                "app",
                &Packages::default(),
                &Goal::Analyze,
                Some(&ANALYZER),
            );
            assert!(out.diags.is_empty(), "{}", out.render());
            assert_eq!(out.counters.modules_checked.is_empty(), warm);
            let findings = Policy::default().apply(&out.analysis_diags);
            assert_eq!(findings.code, [Code::DeprecatedDeriveClone], "{args}");
            assert_eq!(findings.fixes[0].len, 1);
            let fix = findings.fixes[0].start as usize;
            assert_eq!(findings.fix_safety[fix], hd_diag::FixSafety::Exact);
            let range = findings.fix_edits[fix];
            let start = range.start as usize;
            let mut fixed = source.clone();
            for edit in findings.edits[start..start + range.len as usize]
                .iter()
                .rev()
            {
                fixed.replace_range(
                    edit.span.lo as usize..edit.span.hi as usize,
                    findings.get_text(edit.text),
                );
            }
            assert_eq!(fixed, format!("{retained}{record}"));
        }
    }
}

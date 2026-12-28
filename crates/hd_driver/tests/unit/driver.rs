//! Tests of the driver's crate-root code: program items, unit cycles,
//! cache sections, capabilities, verification,
//! instantiation chains and label codecs.

use std::sync::Arc;

use hd_base::Hash128;
use hd_cache::{EntryKind, MemoryStore};
use hd_driver::sched::SerialOrder;
use hd_project::MemorySources;

use hd_driver::testing::*;
use hd_driver::*;

mod cache_section_tests {
    use super::{Arc, EntryKind, Hash128, LAYOUT, cache_sections};

    #[test]
    fn native_manifest_needs_no_skim_cache_for_full_or_partial_builds() {
        use hd_cache::MemoryStore;
        use hd_project::MemorySources;

        // Every source set keeps rows in `depfiles` records (#2723); std's
        // skim record would show as the run's one `depfiles` read.
        let compile = |store: &MemoryStore, sources: &MemorySources, goal: super::Goal| {
            let host = hd_testkit::serial_host(sources, store);
            let out = super::build_packages(&host, "shop", &super::Packages::default(), &goal);
            assert!(out.diags.is_empty(), "{}", out.render());
            assert!(out.wasm.is_some(), "the program builds");
            assert_eq!(
                out.counters.hit("depfiles") + out.counters.miss("depfiles"),
                0,
                "native std facts come from its manifest, without a skim cache record"
            );
        };

        let full = MemoryStore::default();
        let mut program = MemorySources::default();
        program.insert("main.hd", "pub fn main() -> void: pass\n");
        compile(
            &full,
            &program,
            super::Goal::Program {
                entry: "main".into(),
            },
        );

        let partial = MemoryStore::default();
        let mut repl = MemorySources::default();
        repl.insert(&hd_project::repl_file(1), "+1\n");
        compile(&partial, &repl, super::Goal::ReplInput { input: 1 });

        // A later test build also uses the supplied native manifest facts.
        let mut tests = MemorySources::default();
        tests.insert("tests/one.hd", include_str!("programs/lib/it_one.hd"));
        compile(
            &partial,
            &tests,
            super::Goal::Tests {
                module: None,
                filter: None,
            },
        );
    }

    #[test]
    fn cached_payloads_share_the_loaded_entry_and_keep_it_alive() {
        let key = Hash128(17);
        let toolchain = Hash128(29);
        let encoded = hd_cache::encode_entry(
            EntryKind::Graph,
            LAYOUT,
            key,
            toolchain,
            0,
            &[(0, 0, b"first"), (1, 0, b""), (2, 0, b"third")],
        );
        let old: Arc<[u8]> = Arc::from(hd_cache::encode_entry(
            EntryKind::Graph,
            LAYOUT - 1,
            key,
            toolchain,
            0,
            &[(0, 0, b"old layout")],
        ));
        assert!(cache_sections(&old, key, toolchain).is_none());
        let entry: Arc<[u8]> = Arc::from(encoded);
        let retained = Arc::downgrade(&entry);
        let sections = cache_sections(&entry, key, toolchain).expect("valid entry");
        assert_eq!(sections.len(), 3);
        for section in &sections {
            assert!(Arc::ptr_eq(section.backing(), &entry));
        }
        assert_eq!(sections[0].as_ref(), b"first");
        assert_eq!(sections[1].as_ref(), b"");
        assert_eq!(sections[2].as_ref(), b"third");
        drop(entry);
        assert!(retained.upgrade().is_some());
        assert_eq!(sections[2].as_ref(), b"third");
        drop(sections);
        assert!(retained.upgrade().is_none());
    }
}

mod main_capability_tests {
    use super::*;

    /// The place and the start of each report of a missing grant.
    fn ungranted(out: &Output) -> Vec<String> {
        let told = out.ungranted.iter().map(|d| {
            let (file, line) = (d.file.as_deref().unwrap_or_default(), d.line.unwrap_or(0));
            let needs = d.message.split(", but").next().unwrap_or_default();
            format!("{file}:{line}:{}: {needs}", d.column.unwrap_or(0))
        });
        told.collect()
    }

    #[test]
    fn diagnostics_keep_no_entry_and_the_same_capabilities() -> Result<(), String> {
        let mut files = MemorySources::default();
        files.insert("src/lib.hd", "pub fn value() -> i32: +1\n");
        files.insert(
            "tests/one.hd",
            "it(\"needs console\"):\n    println(\"hello\")\n",
        );
        let check = |check_output| {
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&files, &store);
            let packages = Packages {
                check_output,
                grants: Some(Default::default()),
                ..Packages::default()
            };
            build_packages(&host, "app", &packages, &Goal::CheckTests)
        };
        let full = check(CheckOutput::default());
        let diagnostics = check(CheckOutput::Diagnostics);
        assert!(!full.diags.has_errors(), "{}", full.render());
        assert_eq!(full.render(), diagnostics.render());
        assert_eq!(ungranted(&diagnostics).len(), 1);
        assert_eq!(ungranted(&full), ungranted(&diagnostics));
        assert_eq!(full.files, diagnostics.files);
        for file in ["src/lib.hd", "tests/one.hd"] {
            let Some(m) = full.files.iter().position(|path| path == file) else {
                return Err(format!("missing {file}"));
            };
            assert!(checked_entry(&full, m).is_some());
            assert!(checked_entry(&diagnostics, m).is_none());
        }
        let lines = hd_testkit::stages::spans::lines(&full, &[("app/value", 0)]);
        assert_eq!(lines, [Some(("src/lib.hd".to_owned(), 1))]);
        Ok(())
    }
}

mod verification_tests {
    use super::verifies_tir;

    #[test]
    fn debug_checked_and_requested_builds_verify_checked_bodies() {
        assert!(!verifies_tir(false, false, false));
        for (debug, checked, requested) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            assert!(verifies_tir(debug, checked, requested));
        }
    }
}

mod instantiation_chain_tests {
    use super::*;

    /// Each generic instance's body is built once per run
    /// (`pkg.mono.instance`), however many calls reach it, in dev and
    /// release: `n` types, each with two calls of a never-inlined generic
    /// function, build `n - 1` more instances than one type does, at n
    /// and 10n.
    #[test]
    fn each_generic_instance_is_built_once() {
        use std::fmt::Write as _;
        for (name, packages) in [
            ("dev", Packages::default()),
            (
                "release",
                Packages {
                    level: OptLevel::Optimized,
                    build_profile: BuildProfile::Release,
                    ..Packages::default()
                },
            ),
        ] {
            let built = |n: usize| {
                let mut source = String::from(
                    "use std.meta.inline\n\
                     @inline(.Never)\n\
                     fn depth[T](x: T, k: i32) -> i32:\n    \
                     if k == 0: 0 else: depth(x, k - 1) + 1\n",
                );
                let mut main = String::from("pub fn main() -> void $ Console:\n");
                for i in 0..n {
                    writeln!(source, "struct S{i}:\n    v: i32").unwrap();
                    for _ in 0..2 {
                        writeln!(main, "    println(depth(S{i} {{ v: {i} }}, 2))").unwrap();
                    }
                }
                source.push_str(&main);
                let mut sources = MemorySources::default();
                sources.insert("main.hd", &source);
                let store = hd_testkit::warm_std_store();
                let host = hd_testkit::serial_host(&sources, &store);
                let out = build_packages(
                    &host,
                    "instances_once",
                    &packages,
                    &Goal::Program {
                        entry: "main".into(),
                    },
                );
                assert!(!out.diags.has_errors(), "{}", out.render());
                assert!(out.wasm.is_some());
                out.counters.instances_built
            };
            // One type's run builds `depth` at it plus what `println`
            // needs; each further type adds `depth` at it alone.
            let base = built(1);
            for n in [10, 100] {
                assert_eq!(built(n) - base, n - 1, "{name}, n = {n}");
            }
        }
    }

    /// What a worker prepared for inlining is taken by the others with what
    /// making it read (`selfhost/src/program/copies.hd`): after an edit to a
    /// function that is copied through two others, a release build on eight
    /// threads makes again each body that holds the copy, whichever worker
    /// made that.
    #[test]
    fn a_shared_copy_is_made_again_after_an_edit_to_what_is_inside_it() {
        const PROGRAM: &str = include_str!("../programs/shared_copies.hd");
        let program = |least: &str| {
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &PROGRAM.replace("x * 3 + 1", least));
            sources
        };
        let release = Packages {
            level: OptLevel::Optimized,
            build_profile: BuildProfile::Release,
            ..Packages::default()
        };
        let built = |sources: &MemorySources, store: &MemoryStore, executor| {
            let host = Host {
                executor,
                ..hd_testkit::serial_host(sources, store)
            };
            let goal = Goal::Program {
                entry: "main".into(),
            };
            let out = build_packages(&host, "shared_copies", &release, &goal);
            assert!(!out.diags.has_errors(), "{}", out.render());
            out.wasm.expect("wasm")
        };
        let serial = Executor::Serial(SerialOrder::Priority);
        let (before, after) = (program("x * 3 + 1"), program("x * 3 + 2"));
        let store = MemoryStore::default();
        let cold = built(&before, &store, Executor::Pool(8));
        let warm = built(&after, &store, Executor::Pool(8));
        let one = built(&after, &MemoryStore::default(), serial);
        assert!(cold != one, "the edit changes the program");
        assert!(warm == one, "eight threads, after the edit");
    }

    /// A generic local function is lifted (`pkg.tir.lift`, #2180):
    /// each distinct type arguments make one instance of its enclosing
    /// item, which emits that sub-body. `n` types, each instantiating it
    /// twice, build `n` more instances than one type does, at n and 10n.
    /// Release inlines each call's copy instead, which the stage makes:
    /// `hd_command`'s `stage_work` bounds its work (`local-instances`).
    #[test]
    fn each_local_instantiation_is_one_instance() {
        use std::fmt::Write as _;
        let made = |n: usize| {
            let mut source = String::new();
            let mut main = String::from(
                "pub fn main() -> void $ Console:\n    \
                     fn tag[S](s: S, k: i32) -> i32:\n        k\n",
            );
            for i in 0..n {
                writeln!(source, "struct S{i}:\n    v: i32").unwrap();
                for _ in 0..2 {
                    writeln!(main, "    println(tag(S{i} {{ v: {i} }}, {i}))").unwrap();
                }
            }
            source.push_str(&main);
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &source);
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let out = build_packages(
                &host,
                "local_instances_once",
                &Packages::default(),
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert!(out.wasm.is_some());
            out.counters.instances_built
        };
        let base = made(1);
        for n in [10, 100] {
            assert_eq!(made(n) - base, n - 1, "n = {n}");
        }
    }
}

mod native_release_metadata_tests {
    use super::*;

    #[test]
    fn metadata_query_checks_no_bodies_as_program_size_grows() {
        for count in [10, 100] {
            let mut text = include_str!(
                "../../../../spec/conformance/cli/native-release-path/provider/src/lib.hd"
            )
            .to_owned();
            for number in 0..count {
                text.push_str(
                    &include_str!("programs/lib/native_metadata_body.hd")
                        .replace("INDEX", &number.to_string()),
                );
            }
            let mut files = MemorySources::default();
            files.insert("src/lib.hd", &text);
            let store = MemoryStore::default();
            let host = hd_testkit::serial_host(&files, &store);
            let packages = Packages {
                host_packages: vec![HostPackage {
                    package: 0,
                    identity: "/local/native-metadata".to_owned(),
                    versioned_source: None,
                    declarations: Some(hd_project::HostDeclarations {
                        providers: Some(vec![hd_project::HostProvider {
                            trait_path: "Probe".to_owned(),
                            path: None,
                            c: Some("hd_probe".to_owned()),
                            malformed: None,
                            line: 1,
                        }]),
                        line: 1,
                    }),
                    manifest: "hd.toml".to_owned(),
                }],
                host_declaration_sources: vec![&files],
                ..Packages::default()
            };
            for _ in 0..2 {
                let (out, owners) = package_hosts(&host, "app", &packages);
                assert!(!out.diags.has_errors(), "{}", out.render());
                // The trait's path and the name that a manifest grants it by.
                let said = |text: &str| owners.windows(text.len()).any(|w| w == text.as_bytes());
                assert!(said("Probe") && said("pkg.Probe"));
                assert!(out.counters.modules_checked.is_empty());
                assert_eq!(out.counters.bodies_decoded, 0);
                assert_eq!(out.counters.emitted, 0);
                assert!(out.wasm.is_none());
            }
            let checked = build_packages(&host, "app", &packages, &Goal::Analyze);
            assert!(!checked.diags.has_errors(), "{}", checked.render());
            assert!(
                !checked.counters.modules_checked.is_empty(),
                "metadata must not publish a completed body-check result"
            );
        }
    }
}

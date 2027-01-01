//! Tests of the driver's crate-root code: program items, unit cycles,
//! cache sections, capabilities and verification.

use std::sync::Arc;

use hd_base::Hash128;
use hd_cache::{EntryKind, MemoryStore};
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
                modules: None,
                filter: None,
                link: true,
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
            assert!(!full.bodies(m).is_empty());
            assert!(diagnostics.bodies(m).is_empty());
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

mod native_release_metadata_tests {
    use super::*;

    /// A test run leaves out the module of an executable, whose host trait the
    /// manifest still lists: `[host]` is checked against the package's sources
    /// on disk, not against those of the build.
    #[test]
    fn a_listed_host_trait_may_be_in_a_module_that_the_build_leaves_out() {
        let probe = include_str!(
            "../../../../spec/conformance/cli/native-release-path/provider/src/lib.hd"
        );
        let mut built = MemorySources::default();
        built.insert(
            "src/lib.hd",
            &include_str!("programs/lib/native_metadata_body.hd").replace("INDEX", "0"),
        );
        let mut on_disk = built.clone();
        on_disk.insert("src/server.hd", probe);
        let store = MemoryStore::default();
        let host = hd_testkit::serial_host(&built, &store);
        let checked = |sources: &MemorySources| {
            let packages = Packages {
                host_packages: vec![listing("server.Probe")],
                host_declaration_sources: vec![sources],
                ..Packages::default()
            };
            build_packages(&host, "app", &packages, &Goal::Analyze)
        };
        let out = checked(&on_disk);
        assert!(!out.diags.has_errors(), "{}", out.render());
        let nowhere = checked(&built).render();
        assert!(nowhere.contains("`server.Probe` is listed"), "{nowhere}");
    }

    /// The root package, whose `[host]` lists the trait at `trait_path`.
    fn listing(trait_path: &str) -> HostPackage {
        HostPackage {
            package: 0,
            identity: "/local/native-metadata".to_owned(),
            versioned_source: None,
            declarations: Some(hd_project::HostDeclarations {
                providers: Some(vec![hd_project::HostProvider {
                    trait_path: trait_path.to_owned(),
                    path: None,
                    c: Some("hd_probe".to_owned()),
                    malformed: None,
                    line: 1,
                }]),
                line: 1,
            }),
            manifest: "hd.toml".to_owned(),
        }
    }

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
                host_packages: vec![listing("Probe")],
                host_declaration_sources: vec![&files],
                ..Packages::default()
            };
            for _ in 0..2 {
                let (reply, counters) =
                    hd_driver::run_cmd(&host, "app", &packages, &Goal::Analyze, 3, &[])
                        .expect("granted ok");
                assert_eq!(reply.first(), Some(&1), "expected ok owners reply");
                let mut rr = hd_base::wire::Reader::new(&reply[1..]);
                let owners = rr.blob();
                // The trait's path and the name that a manifest grants it by.
                let said = |text: &str| owners.windows(text.len()).any(|w| w == text.as_bytes());
                assert!(said("Probe") && said("pkg.Probe"));
                assert!(!counters.tasks.contains_key("Body"));
                assert_eq!(counters.bodies_decoded, 0);
                assert_eq!(counters.emitted, 0);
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

mod rta_devirt_cache_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn adding_second_impl_invalidates_devirtualized_cache() {
        let store = hd_testkit::warm_std_store();
        let packages = Packages {
            level: hd_base::OptLevel::Optimized,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let lib = include_str!("programs/one-impl-then-two/ops.hd");
        let one_impl = include_str!("programs/one-impl-then-two/one.hd");
        let two_impls = include_str!("programs/one-impl-then-two/two.hd");
        let mut files = MemorySources::default();
        files.insert("src/ops.hd", lib);
        files.insert("src/main.hd", one_impl);
        let host = hd_testkit::serial_host(&files, &store);
        let first = build_packages(&host, "app", &packages, &goal);
        assert!(!first.diags.has_errors(), "{}", first.render());
        let first_wasm = first.wasm.expect("first program builds");
        let ran1 = hd_testkit::stages::node_host::run(&first_wasm, &[], Duration::from_secs(30))
            .expect("first program runs");
        assert_eq!(ran1.exit, 0);
        assert_eq!(String::from_utf8_lossy(&ran1.stdout), "15\n");

        // Edit only `main.hd` to add a second `Op` impl while keeping `ops.hd`
        // untouched and reusing the exact same `MemoryStore`.
        files.insert("src/main.hd", two_impls);
        let host = hd_testkit::serial_host(&files, &store);
        let second = build_packages(&host, "app", &packages, &goal);
        assert!(!second.diags.has_errors(), "{}", second.render());
        let second_wasm = second.wasm.expect("second program builds");
        let ran2 = hd_testkit::stages::node_host::run(&second_wasm, &[], Duration::from_secs(30))
            .expect("second program runs");
        assert_eq!(ran2.exit, 0);
        assert_eq!(String::from_utf8_lossy(&ran2.stdout), "15\n21\n");
    }
}

mod cold_attr_cache_tests {
    use super::*;

    /// A native caller's stored unit records `COLD` on calls to `@cold`
    /// callees (`emit/direct.hd`). Adding `@cold` to a callee in another
    /// module must change the callee's declaration fingerprint so a warm
    /// rebuild on the same store under `HD_VERIFY` (`verify_tir`) re-emits
    /// the untouched caller's unit and matches a cold build byte-for-byte.
    #[test]
    fn adding_cold_to_callee_re_emits_native_caller_unit() {
        let store = hd_testkit::warm_std_store();
        let packages = Packages {
            target: EngineTarget::Native,
            level: OptLevel::Optimized,
            build_profile: BuildProfile::Release,
            verify_tir: true,
            cache_verification: CacheVerification::Always,
            ..Packages::default()
        };
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let main_src = concat!(
            "use std.meta.inline\n",
            "use pkg.helper.helper\n\n",
            "@inline(.Never)\n",
            "fn caller(n: i64) -> i64:\n",
            "    helper(n, 0) + 1\n\n",
            "pub fn main() -> void $ Console:\n",
            "    println(\"${caller(10)}\")\n",
        );
        let helper_plain = concat!(
            "use std.meta.cold\n\n",
            "pub fn helper(n: i64, acc: i64) -> i64:\n",
            "    if n <= 0:\n",
            "        return acc\n",
            "    helper(n - 1, acc + n)\n",
        );
        let helper_cold = concat!(
            "use std.meta.cold\n\n",
            "@cold\n",
            "pub fn helper(n: i64, acc: i64) -> i64:\n",
            "    if n <= 0:\n",
            "        return acc\n",
            "    helper(n - 1, acc + n)\n",
        );

        let mut files = MemorySources::default();
        files.insert("src/helper.hd", helper_plain);
        files.insert("src/main.hd", main_src);

        let first = build_packages(
            &hd_testkit::serial_host(&files, &store),
            "app",
            &packages,
            &goal,
        );
        assert!(!first.diags.has_errors(), "{}", first.render());
        let first_wasm = first.wasm.expect("first native build succeeds");
        assert!(
            first
                .counters
                .units_emitted
                .iter()
                .any(|u| u == "app/main/caller"),
            "initial build emits caller: {:?}",
            first.counters.units_emitted
        );

        // Unchanged warm rebuild reuses the caller's stored unit.
        let again = build_packages(
            &hd_testkit::serial_host(&files, &store),
            "app",
            &packages,
            &goal,
        );
        assert!(!again.diags.has_errors(), "{}", again.render());
        assert!(
            !again
                .counters
                .units_emitted
                .iter()
                .any(|u| u == "app/main/caller"),
            "unchanged warm rebuild must reuse caller's stored unit: {:?}",
            again.counters.units_emitted
        );

        // Add `@cold` to `helper` only; `main.hd` stays untouched.
        files.insert("src/helper.hd", helper_cold);
        let second = build_packages(
            &hd_testkit::serial_host(&files, &store),
            "app",
            &packages,
            &goal,
        );
        assert!(!second.diags.has_errors(), "{}", second.render());
        let second_wasm = second.wasm.expect("warm rebuild after @cold succeeds");
        assert!(
            second
                .counters
                .units_emitted
                .iter()
                .any(|u| u == "app/main/caller"),
            "adding @cold to callee must re-emit caller's stored unit: {:?}",
            second.counters.units_emitted
        );
        assert!(
            second_wasm != first_wasm,
            "adding @cold to callee must change the emitted native call"
        );

        let fresh_store = hd_testkit::warm_std_store();
        let cold = build_packages(
            &hd_testkit::serial_host(&files, &fresh_store),
            "app",
            &packages,
            &goal,
        );
        assert!(!cold.diags.has_errors(), "{}", cold.render());
        assert!(
            second_wasm == cold.wasm.expect("cold build succeeds"),
            "warm rebuild after @cold must match a cold build byte-for-byte"
        );
    }
}

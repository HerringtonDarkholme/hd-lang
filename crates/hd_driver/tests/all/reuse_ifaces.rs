//! `Packages::reuse` (#1423): a later build takes each unit interface an
//! earlier build of the caller left, instead of reading and decoding its
//! row again, and builds what a build without it builds. A unit whose key
//! moved is built as usual.

use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::{Executor, Goal, Host, Output, Packages, Reuse, build_packages};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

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

const MAIN: &str = include_str!("programs/reuse_ifaces/main.hd");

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
    // What the program build decoded is its own count, not the check's.
    assert!(
        reused.counters.iface_records <= fresh.counters.iface_records,
        "{} > {}",
        reused.counters.iface_records,
        fresh.counters.iface_records
    );
}

#[test]
fn later_members_build_each_root_interface_and_header_once_across_roles() {
    let store = MemoryStore::default();
    let seed = Reuse::for_checks();
    assert!(seed.for_member().is_none());
    build(MAIN, &store, &Goal::Analyze, Some(&seed));

    for ty in ["i64", "i16"] {
        let edited = MAIN.replace("-> i32:", &format!("-> {ty}:"));
        let member = seed.for_member().unwrap();
        let library = build(&edited, &store, &Goal::Analyze, Some(&member));
        let tests = build(&edited, &store, &Goal::CheckTests, Some(&member));
        for output in [&library, &tests] {
            assert!(!output.diags.has_errors(), "{}", output.render());
        }
        assert_eq!(library.counters.ifaces_built.len(), 1);
        assert_eq!(library.counters.computed("HeaderCheck"), 1);
        assert!(tests.counters.ifaces_built.is_empty());
        assert_eq!(tests.counters.computed("HeaderCheck"), 0);
    }
}

#[test]
fn reused_roles_publish_the_same_records_cold_and_after_an_edit() {
    let shared = MemoryStore::default();
    let separate = MemoryStore::default();
    let edited = MAIN.replace("-> i32:\n    41", "-> i64:\n    41");
    for text in [MAIN, edited.as_str(), MAIN] {
        let reuse = Reuse::for_checks();
        // A named set is eligible for the whole-package result, like
        // each member on disk. Compare that entry as well as unit rows.
        let mut src = MemorySources::named("workspace-role");
        src.insert("main.hd", text);
        let check = |store: &MemoryStore, goal: &Goal, reuse| {
            let host = hd_testkit::serial_host(&src, store);
            let packages = Packages {
                reuse,
                ..Packages::default()
            };
            build_packages(&host, "app", &packages, goal)
        };
        let replay = Reuse::for_checks();

        for goal in [Goal::Analyze, Goal::CheckTests] {
            let a = check(&shared, &goal, Some(&reuse));
            let b = check(&separate, &goal, None);
            assert!(!b.diags.has_errors(), "{}", b.render());
            assert_eq!(a.render(), b.render());
            assert_eq!(a.counters.hit("package"), b.counters.hit("package"));
            assert_eq!(
                check(&shared, &goal, Some(&replay)).counters.hit("package"),
                1
            );
            if matches!(goal, Goal::CheckTests) {
                assert!(a.counters.ifaces_built.is_empty());
            }
            for (source, other) in [(&shared, &separate), (&separate, &shared)] {
                for (kind, key) in source.drain_new() {
                    if kind == EntryKind::Depfiles {
                        assert!(
                            source.get(kind, &key) == other.get(kind, &key),
                            "{goal:?} {key:?}"
                        );
                    }
                }
            }
        }
    }
    // A caller requesting a full Output must bypass the package hit.
    let mut src = MemorySources::named("workspace-role");
    src.insert("main.hd", MAIN);
    let host = hd_testkit::serial_host(&src, &separate);
    let full = Reuse::default();
    let packages = Packages {
        reuse: Some(&full),
        ..Packages::default()
    };
    assert_eq!(
        build_packages(&host, "app", &packages, &Goal::Analyze)
            .counters
            .hit("package"),
        0
    );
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

/// A crossing parameter whose marker names nothing keeps its function: a
/// check that reads the interface back reports the marker alone, as the
/// check that built it did.
#[test]
fn a_function_with_an_unknown_marker_is_read_back() {
    let user = include_str!("programs/reuse_ifaces/unknown_marker_user.hd");
    let check = |main: &str, store: &MemoryStore| {
        let mut src = MemorySources::default();
        src.insert("main.hd", main);
        src.insert(
            "low.hd",
            include_str!("programs/reuse_ifaces/unknown_marker.hd"),
        );
        let host = hd_testkit::serial_host(&src, store);
        build_packages(&host, "app", &Packages::default(), &Goal::Analyze)
    };
    let store = MemoryStore::default();
    let cold = check(user, &store);
    assert!(cold.render().contains("unknown-trait"), "{}", cold.render());
    assert_eq!(cold.diags.len(), 1, "{}", cold.render());
    // The user's body is checked again, over the stored interface.
    let warm = check(&user.replace(": 1)", ": 2)"), &store);
    assert!(warm.counters.ifaces_built.is_empty());
    assert_eq!(warm.render(), cold.render());
}

/// A new run decodes the anonymous sum from its stored interface and bodies,
/// preserving nested positional identities through checking and collection.
#[test]
fn anonymous_sums_survive_warm_interface_and_body_reads() {
    let text = include_str!("programs/reuse_ifaces/anonymous_sums.hd");
    assert_anonymous_warm_reads(text);
}

/// Fixed, nested and rest products keep their shape through both cache layers.
#[test]
fn anonymous_products_survive_warm_interface_and_body_reads() {
    let text = include_str!("programs/reuse_ifaces/anonymous_products.hd");
    assert_anonymous_warm_reads(text);
}

fn assert_anonymous_warm_reads(text: &str) {
    let store = hd_testkit::warm_std_store();
    let cold = build(text, &store, &program(), None);
    assert!(cold.wasm.is_some(), "{}", cold.render());
    let warm = build(text, &store, &program(), None);
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert_eq!(warm.wasm, cold.wasm);
    assert_eq!(warm.render(), cold.render());
    assert!(warm.counters.ifaces_built.is_empty());
    assert!(warm.counters.bodies_owned.is_empty());
}

/// A facade's export target changes only diagnostic repair metadata: both
/// declarations and the importer stay byte-identical (#2376).
#[test]
fn facade_redirects_refresh_private_import_fixes_in_both_directions() -> Result<(), String> {
    use hd_base::Span;
    use hd_diag::FixSafety;

    fn analyze(text: &str, store: &MemoryStore, order: SerialOrder) -> Result<Output, String> {
        let case = hd_testkit::stages::parse(text)?;
        let mut sources = MemorySources::default();
        sources.insert("main.hd", &case.program.text);
        for (path, text) in &case.program.files {
            sources.insert(path, text);
        }
        let host = Host {
            executor: Executor::Serial(order),
            ..hd_testkit::serial_host(&sources, store)
        };
        Ok(hd_driver::build(&host, "facade_fix_cache", &Goal::Analyze))
    }
    type Fix = (String, FixSafety, Vec<(Span, String)>);
    fn snapshot(out: &Output) -> (String, Vec<Fix>) {
        let d = &out.diags;
        let fixes = d
            .content_order()
            .into_iter()
            .flat_map(|row| {
                let range = d.fixes[row];
                (range.start..range.start + range.len).map(|fix| {
                    let fix = fix as usize;
                    let range = d.fix_edits[fix];
                    let edits = (range.start..range.start + range.len)
                        .map(|edit| {
                            let edit = &d.edits[edit as usize];
                            (edit.span, d.get_text(edit.text).to_owned())
                        })
                        .collect();
                    (
                        d.get_text(d.fix_title[fix]).to_owned(),
                        d.fix_safety[fix],
                        edits,
                    )
                })
            })
            .collect();
        (out.render(), fixes)
    }
    let single = include_str!("programs/reuse_ifaces/facade-fix.hd");
    let grouped = single
        .replace(
            "use pkg.api.hidden.take",
            "use pkg.api.hidden.{take as grab}",
        )
        .replace("    take()", "    grab()");
    let namespace = single
        .replace("use pkg.api.hidden.take", "use pkg.api.hidden")
        .replace("    take()", "    hidden.take()");
    for (before, replacement) in [
        (single.to_owned(), Some("pkg.api.take")),
        (grouped, Some("pkg.api")),
        (namespace, None),
    ] {
        let after = before.replace("pub use self.visible.{take}", "pub use self.hidden.{take}");
        assert_ne!(before, after);
        let cold_before = snapshot(&analyze(
            &before,
            &MemoryStore::default(),
            SerialOrder::Priority,
        )?);
        let cold_after = snapshot(&analyze(
            &after,
            &MemoryStore::default(),
            SerialOrder::Priority,
        )?);
        assert!(cold_before.1.is_empty());
        assert_eq!(cold_after.1.len(), usize::from(replacement.is_some()));
        if let Some(replacement) = replacement {
            let fix = &cold_after.1[0];
            assert_eq!(fix.1, FixSafety::Exact);
            assert_eq!(fix.2.len(), 1);
            assert_eq!(fix.2[0].1, replacement);
        }
        for order in [
            SerialOrder::Priority,
            SerialOrder::Fifo,
            SerialOrder::Shuffled(7),
        ] {
            let store = MemoryStore::default();
            assert_eq!(snapshot(&analyze(&before, &store, order)?), cold_before);
            for (source, expected) in [
                (&before, &cold_before),
                (&after, &cold_after),
                (&before, &cold_before),
                (&after, &cold_after),
            ] {
                let warm = analyze(source, &store, order)?;
                assert_eq!(&snapshot(&warm), expected, "{order:?}");
                assert!(
                    warm.counters
                        .ifaces_built
                        .iter()
                        .all(|module| module.starts_with("facade_fix_cache.")),
                    "{:?}",
                    warm.counters.ifaces_built
                );
            }
            let unchanged = analyze(&after, &store, order)?;
            assert_eq!(snapshot(&unchanged), cold_after);
            assert!(unchanged.counters.ifaces_built.is_empty());
        }
    }
    Ok(())
}

/// Across changing REPL source sets, only the package interfaces carry
/// over. A build without shared interners must emit the same linked input.
#[test]
fn session_interface_reuse_saves_decodes_and_preserves_linked_inputs() -> Result<(), String> {
    let store = crate::warm_store();
    let mut src = MemorySources::named("repl-reuse");
    let mut session = hd_driver::Session::linked();
    let reuse = Reuse::default();
    let (mut reused_records, mut fresh_records) = (0, 0);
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
            reused_records += kept.counters.iface_records;
            fresh_records += fresh.counters.iface_records;
        }
        session.add(kept.session_added.ok_or("missing linked input")?);
    }
    assert!(
        reused_records < fresh_records,
        "{reused_records} vs {fresh_records}"
    );
    Ok(())
}

/// A dependency's unit record follows its own identity across consumers,
/// including different import aliases, checking roles and simultaneous runs.
#[test]
fn dependency_units_are_shared_across_roots_and_roles() {
    use hd_cache::SingleFlight;
    use hd_driver::Dependency;
    use hd_project::{SourceEntry, SourceSet};
    use std::sync::Arc;

    struct Library(MemorySources, bool);
    impl SourceSet for Library {
        fn list(&self) -> Vec<SourceEntry> {
            self.0.list()
        }
        fn read(&self, path: &str) -> Option<Arc<[u8]>> {
            self.0.read(path)
        }
        fn identity(&self) -> Option<hd_base::Hash128> {
            self.0.identity()
        }
        fn partial(&self) -> bool {
            self.1
        }
    }
    let library = |partial: bool| {
        let mut src = MemorySources::named("shared-library");
        if partial {
            src.insert("src/lib.hd", MAIN);
        } else {
            src.insert(
                "src/lib.hd",
                include_str!("programs/reuse_ifaces/library.hd"),
            );
            src.insert("src/extra.hd", MAIN);
        }
        Library(src, partial)
    };
    let run = |store: &dyn CacheStore, lib: &Library, root: &str, alias: &str, goal: &Goal| {
        let mut src = MemorySources::default();
        let main = include_str!("programs/reuse_ifaces/consumer.hd");
        src.insert(
            "src/main.hd",
            &main.replace("dep.place", &format!("dep.{alias}")),
        );
        let host = hd_testkit::serial_host(&src, store);
        let packages = Packages {
            requires: vec![(alias.to_owned(), 1)],
            deps: vec![Dependency {
                name: "place".to_owned(),
                identity: "/w/place".to_owned(),
                sources: lib,
                requires: Vec::new(),
                fetched: false,
            }],
            ..Packages::default()
        };
        build_packages(&host, root, &packages, goal)
    };

    let full = library(false);
    let store = MemoryStore::default();
    let first = run(&store, &full, "alpha", "place", &Goal::Analyze);
    assert!(!first.diags.has_errors(), "{}", first.render());
    let built = |o: &Output| o.counters.ifaces_built.iter().any(|p| p == "place");
    assert!(built(&first));
    assert!(
        first
            .counters
            .ifaces_built
            .iter()
            .any(|p| p == "place.extra"),
        "{:?}",
        first.counters.ifaces_built
    );
    let second =
        |store: &dyn CacheStore, lib: &Library| run(store, lib, "beta", "other", &Goal::CheckTests);
    let fresh = MemoryStore::default();
    let cold = second(&fresh, &full);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert!(built(&cold));
    let warm = second(&store, &full);
    assert!(!built(&warm));
    assert_eq!(warm.ifaces, cold.ifaces);
    assert_eq!(warm.render(), cold.render());
    for (kind, key) in fresh.drain_new() {
        if kind == EntryKind::Depfiles {
            assert!(fresh.get(kind, &key) == store.get(kind, &key), "{key:?}");
        }
    }

    let changed = second(&store, &library(true));
    assert!(built(&changed));
    assert!(changed.diags.has_errors());
    let restored = second(&store, &full);
    assert_eq!(restored.render(), cold.render());
    assert_eq!(restored.ifaces, cold.ifaces);
    assert!(
        !restored
            .counters
            .ifaces_built
            .iter()
            .any(|p| p == "place.extra")
    );

    let shared = SingleFlight::new(MemoryStore::default(), &[EntryKind::Graph]);
    std::thread::scope(|scope| {
        let other = scope.spawn(|| second(&shared.run(), &full));
        let a = run(&shared.run(), &full, "alpha", "place", &Goal::Analyze);
        let b = other
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error));
        assert_eq!(a.ifaces, first.ifaces);
        assert_eq!(b.ifaces, cold.ifaces);
        assert_ne!(built(&a), built(&b));
    });
}

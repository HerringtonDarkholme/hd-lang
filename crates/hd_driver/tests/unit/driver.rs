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
    /// made that. One thread shares nothing.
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
            (out.wasm.expect("wasm"), out.counters.inline_work)
        };
        let serial = Executor::Serial(SerialOrder::Priority);
        let (before, after) = (program("x * 3 + 1"), program("x * 3 + 2"));
        let store = MemoryStore::default();
        let (cold, _) = built(&before, &store, Executor::Pool(8));
        let (warm, _) = built(&after, &store, Executor::Pool(8));
        let (one, work) = built(&after, &MemoryStore::default(), serial);
        assert!(cold != one, "the edit changes the program");
        assert!(warm == one, "eight threads, after the edit");
        assert_eq!(work.taken, 0);
        // Each function once: the 12, the three that they copy, and those
        // of std that `main` runs.
        assert!(work.preparations < 200, "{work:?}");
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

    #[test]
    fn inline_eligibility_work_is_linear_in_both_namespaces() {
        use std::fmt::Write as _;

        // Each width adds one fixed four-call body. The shared Always chain
        // has depth 20, so neither namespace adds a walk per call or depth.
        for standard in [false, true] {
            for release in [false, true] {
                let mut measured = Vec::new();
                for width in [250, 1000] {
                    let mut source = String::from("use std.meta.inline\n");
                    for (name, hint) in [
                        ("ordinary", ""),
                        ("preferred", "@inline(.Auto)\n"),
                        ("required", "@inline(.Always)\n"),
                        ("outlined", "@inline(.Never)\n"),
                    ] {
                        let _ = writeln!(source, "{hint}fn {name}(x: i32) -> i32: x ^ 1");
                    }
                    for depth in (0..20).rev() {
                        let tail = if depth == 19 {
                            "outlined(x)".to_owned()
                        } else {
                            format!("level_{}(x)", depth + 1)
                        };
                        let _ = writeln!(
                            source,
                            "@inline(.Always)\nfn level_{depth}(x: i32) -> i32: {tail}"
                        );
                    }
                    for i in 0..width {
                        let _ = writeln!(
                            source,
                            "fn part_{i}(x: i32) -> i32: \
                             level_0(required(preferred(ordinary(x))))"
                        );
                    }
                    let (mut sources, package, file, module) = if standard {
                        (
                            hd_testkit::std_sources(),
                            "std",
                            "rt_tests/stage_case.hd",
                            "rt_tests.stage_case",
                        )
                    } else {
                        (MemorySources::default(), "app", "main.hd", "main")
                    };
                    sources.insert(file, &source);
                    let store = MemoryStore::default();
                    let host = hd_testkit::serial_host(&sources, &store);
                    let out = build_packages(
                        &host,
                        package,
                        &Packages {
                            level: if release {
                                OptLevel::Optimized
                            } else {
                                OptLevel::Dev
                            },
                            build_profile: if release {
                                BuildProfile::Release
                            } else {
                                BuildProfile::Checked
                            },
                            std_leaf: standard.then_some(file),
                            ..Packages::default()
                        },
                        &Goal::Fixture {
                            modules: vec![module.into()],
                        },
                    );
                    assert!(!out.diags.has_errors(), "{}", out.render());
                    assert!(out.wasm.is_some());
                    let work = out.counters.inline_work;
                    eprintln!(
                        "inline namespace std={standard} release={release} width={width}: {work:?}"
                    );
                    assert!(work.rows >= width, "{work:?}");
                    measured.push(work);
                }
                let (small, large) = (measured[0], measured[1]);
                assert!(large.preparations <= 4 * small.preparations);
                assert!(large.rows <= 4 * small.rows);
                assert!(large.depth <= small.depth);
            }
        }
    }

    #[test]
    fn pathological_optimized_chains_have_linear_callee_preparation_work() {
        let mut measured = Vec::new();
        for count in [1000, 10000] {
            let template = include_str!("inline_chain.hd");
            let (_, rest) = template
                .split_once("# @section: function\n")
                .expect("function section");
            let (function, rest) = rest
                .split_once("# @section: last\n")
                .expect("last function section");
            let (last, main) = rest.split_once("# @section: main\n").expect("main section");
            let mut source = String::new();
            for i in 0..count {
                let body = if i + 1 == count { last } else { function };
                source.push_str(
                    &body
                        .replace("{{INDEX}}", &i.to_string())
                        .replace("{{NEXT}}", &(i + 1).to_string()),
                );
            }
            source.push_str(main);
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &source);
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let out = build_packages(
                &host,
                "inline_chain",
                &Packages {
                    level: OptLevel::Optimized,
                    build_profile: BuildProfile::Release,
                    ..Packages::default()
                },
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert!(out.wasm.is_some());
            let work = out.counters.inline_work;
            eprintln!("inliner chain {count}: {work:?}");
            assert!(work.preparations >= count, "{work:?}");
            assert!(work.preparations <= count + 1000, "{work:?}");
            assert!(work.rows <= 32 * count + 10_000, "{work:?}");
            assert_eq!(work.depth, count);
            measured.push(work);
        }
        assert!(measured[1].preparations <= 11 * measured[0].preparations);
        assert!(measured[1].rows <= 11 * measured[0].rows);
    }

    /// The release inliner's work over `width` chains of `depth` calls,
    /// each link `g_{branch}_{level}(x)` calling the next as `link`
    /// writes it, awaited or not, and `main` calling each chain's first.
    fn wide_deep_work(
        width: usize,
        depth: usize,
        awaited: bool,
        link: &str,
    ) -> hd_driver::InlineWork {
        use std::fmt::Write as _;
        let bang = if awaited { "!" } else { "" };
        let mut source = String::new();
        for branch in 0..width {
            for level in 0..depth {
                let tail = if level + 1 == depth {
                    "x".to_owned()
                } else {
                    link.replace("{next}", &format!("g_{branch}_{}{bang}(x)", level + 1))
                };
                writeln!(source, "fn g_{branch}_{level}{bang}(x: i32) -> i32: {tail}").unwrap();
            }
        }
        source.push_str("pub fn main");
        source.push_str(bang);
        source.push_str("() -> void $ Console:\n    let x = 7i32\n");
        for branch in 0..width {
            writeln!(source, "    x = g_{branch}_0{bang}(x)").unwrap();
        }
        source.push_str("    println(x)\n");
        let mut sources = MemorySources::default();
        sources.insert("main.hd", &source);
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&sources, &store);
        let out = build_packages(
            &host,
            "inline_tree",
            &Packages {
                level: OptLevel::Optimized,
                build_profile: BuildProfile::Release,
                ..Packages::default()
            },
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some());
        let work = out.counters.inline_work;
        eprintln!("inliner {width}x{depth}, awaited={awaited}, {link}: {work:?}");
        work
    }

    #[test]
    fn pathological_wide_deep_inlining_shares_prepared_callees() {
        for awaited in [false, true] {
            let mut measured = Vec::new();
            for width in [100, 1000] {
                let depth = 20;
                let work = wide_deep_work(width, depth, awaited, "{next} + 1i32");
                let nodes = width * depth;
                assert!(work.preparations <= nodes + 1000, "{work:?}");
                assert!(work.rows <= 32 * nodes + 10_000, "{work:?}");
                assert_eq!(work.depth, depth);
                measured.push(work);
            }
            assert!(measured[1].preparations <= 11 * measured[0].preparations);
            assert!(measured[1].rows <= 11 * measured[0].rows);
        }
    }

    /// A chain of forwarders is resolved once per link: each call of one
    /// calls the chain's end (`hd_driver::opt::inline` `call_forwarded`), so no
    /// copy nests a link's copy and the work is linear in the links.
    #[test]
    fn pathological_forwarder_chains_collapse_to_their_end() {
        for awaited in [false, true] {
            let mut measured = Vec::new();
            for width in [100, 1000] {
                let depth = 20;
                let work = wide_deep_work(width, depth, awaited, "{next}");
                let nodes = width * depth;
                assert!(work.preparations <= nodes / 4 + 1000, "{work:?}");
                assert!(work.rows <= 32 * nodes + 10_000, "{work:?}");
                assert!(work.depth < depth, "{work:?}");
                measured.push(work);
            }
            assert!(measured[1].preparations <= 11 * measured[0].preparations);
            assert!(measured[1].rows <= 11 * measured[0].rows);
        }
    }

    /// #3034: a caller prices a callee by its simplified copy, so each
    /// level's `require` closure, which only a copied `pass` received,
    /// is gone before the level above judges it, and each level copies
    /// the one below. Each instance's copy is simplified once, however
    /// many levels sit above it: no simplification repeats per caller or
    /// depth, so the work grows with the instances, width times depth.
    #[test]
    fn pathological_wide_deep_chains_simplify_each_callee_once() {
        use std::fmt::Write as _;
        let mut measured = Vec::new();
        for width in [100, 1000] {
            let depth = 20;
            let mut source = String::from("use std.contract.require\n");
            for branch in 0..width {
                for level in 0..depth {
                    let tail = if level + 1 == depth {
                        "x + 1".to_owned()
                    } else {
                        format!("g_{branch}_{}(x)", level + 1)
                    };
                    writeln!(source, "fn g_{branch}_{level}(x: i32) -> i32:").unwrap();
                    writeln!(source, "    require(\"x is positive\"):").unwrap();
                    writeln!(source, "        x > 0").unwrap();
                    writeln!(source, "    {tail}").unwrap();
                }
            }
            source.push_str("pub fn main() -> void $ Console:\n");
            source.push_str("    let x = 7i32\n");
            for branch in 0..width {
                writeln!(source, "    x = g_{branch}_0(x)").unwrap();
            }
            source.push_str("    println(x)\n");
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &source);
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let out = build_packages(
                &host,
                "inline_simplified",
                &Packages {
                    level: OptLevel::Optimized,
                    build_profile: BuildProfile::Release,
                    ..Packages::default()
                },
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert!(out.wasm.is_some());
            let work = out.counters.inline_work;
            eprintln!("simplified {width}x{depth}: {work:?}");
            let nodes = width * depth;
            // Every level but the leaf is prepared and simplified, once.
            assert!(work.simplified >= nodes - width, "{work:?}");
            assert!(work.simplified <= work.preparations, "{work:?}");
            assert!(work.preparations <= nodes + 1000, "{work:?}");
            // Preparation reaches the leaf's own copy of `require`, one
            // frame below it: no level's closure stops the walk.
            assert_eq!(work.depth, depth + 1);
            measured.push(work);
        }
        assert!(measured[1].simplified <= 11 * measured[0].simplified);
        assert!(measured[1].preparations <= 11 * measured[0].preparations);
        assert!(measured[1].rows <= 11 * measured[0].rows);
    }

    #[test]
    fn pathological_plain_chains_build_with_linear_instance_body_work() {
        let mut counts = Vec::new();
        for count in [1000, 10000] {
            let mut source = String::new();
            for i in 0..count {
                use std::fmt::Write as _;
                if i + 1 == count {
                    writeln!(source, "fn g_{i}(x: i32) -> i32: x").unwrap();
                } else {
                    writeln!(source, "fn g_{i}(x: i32) -> i32: g_{}(x)", i + 1).unwrap();
                }
            }
            source.push_str("pub fn main() -> void $ Console: println(g_0(7))\n");
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &source);
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let out = build_packages(
                &host,
                "chain",
                &Packages::default(),
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert!(out.wasm.is_some());
            let work = out.counters.bodies_decoded;
            assert!(
                (count..=count + 1000).contains(&work),
                "{count} calls: {work} decoded bodies"
            );
            counts.push(work);
        }
        assert!(counts[1] <= 11 * counts[0], "decoded bodies: {counts:?}");
    }

    /// A chain of `n` generic aliases, each naming the one before twice,
    /// writes each distinct type once when the dev link fingerprints the
    /// declarations (#2423): the rows grow with `n`, not `n²`.
    #[test]
    fn an_alias_chain_fingerprints_its_declarations_in_linear_work() {
        let mut rows = Vec::new();
        for n in [200, 800] {
            use std::fmt::Write as _;
            let mut source = String::from("trait Source:\n    type Item\n\n");
            source.push_str("type A0[S < Source] = S::Item\n");
            for i in 1..=n {
                let p = i - 1;
                let _ = writeln!(source, "type A{i}[S < Source] = (A{p}[S], A{p}[S])");
            }
            let _ = writeln!(source, "fn id[S < Source](s: S, v: A{n}[S]) -> A{n}[S]: v");
            source.push_str("pub fn main() -> void $ Console: println(1)\n");
            let mut sources = MemorySources::default();
            sources.insert("main.hd", &source);
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let goal = Goal::Program {
                entry: "main".into(),
            };
            let out = build_packages(&host, "aliases", &Packages::default(), &goal);
            assert!(out.wasm.is_some(), "{}", out.render());
            let work = out.counters.decl_rows;
            assert!((n..=11 * n).contains(&work), "{n} aliases: {work} rows");
            rows.push(work);
        }
        assert!(rows[1] <= 5 * rows[0], "declaration rows: {rows:?}");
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

#[test]
fn unread_constructors_need_a_termination_and_effect_proof() {
    let store = hd_testkit::warm_std_store();
    for (file, entry, caller, source, expected) in [
        (
            "rt_tests/stage_case.hd",
            "rt_tests.stage_case",
            "probe_constructors",
            include_str!("../cases/ownership/constructor-effects.hd"),
            &[
                ("make_batch", true),
                ("sized_batch", false),
                ("make_index", false),
                ("record_call", false),
                ("consume", false),
            ][..],
        ),
        // Only a module below std.rt can use its allocator decorator.
        (
            "rt/allocator_cleanup.hd",
            "rt.allocator_cleanup",
            "probe_cleanup",
            include_str!("../all/programs/allocator_cleanup.hd"),
            &[("checked_room", false)][..],
        ),
    ] {
        let mut sources = hd_testkit::std_sources();
        sources.insert(file, source);
        let host = hd_testkit::serial_host(&sources, &store);
        arm_call_effects();
        let out = build_packages(
            &host,
            "std",
            &Packages {
                std_leaf: Some(file),
                level: OptLevel::Optimized,
                build_profile: BuildProfile::Release,
                ..Packages::default()
            },
            &Goal::Program {
                entry: entry.into(),
            },
        );
        let calls = take_call_effects();
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some());
        for &(name, expected) in expected {
            let mut selected = calls
                .iter()
                .filter(|c| {
                    c.caller.ends_with(caller) && c.method.rsplit(['.', '/']).next() == Some(name)
                })
                .peekable();
            assert!(
                selected.peek().is_some(),
                "missing {caller}.{name}: {calls:?}"
            );
            for call in selected {
                assert_eq!(call.discardable, expected, "{call:?}");
            }
        }
    }
}

#[test]
fn user_method_effects_ignore_builtin_spelling() {
    let mut sources = MemorySources::default();
    sources.insert(
        "main.hd",
        include_str!("../cases/ownership/resolved-call-effects.hd"),
    );
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    arm_call_effects();
    let out = build_packages(
        &host,
        "effects",
        &Packages {
            level: OptLevel::Optimized,
            build_profile: BuildProfile::Release,
            ..Packages::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    let calls = take_call_effects();
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some());
    for kind in ["static", "generic", "dynamic"] {
        for trait_ in ["quiet", "loud"] {
            let caller = format!("probe_{trait_}_{kind}");
            for name in ["eq", "cmp", "partial_cmp", "sqrt"] {
                let selected: Vec<_> = calls
                    .iter()
                    .filter(|c| {
                        c.caller.ends_with(&caller)
                            && c.method.rsplit(['.', '/']).next() == Some(name)
                    })
                    .collect();
                assert!(!selected.is_empty(), "missing {caller}.{name}: {calls:?}");
                for c in selected {
                    assert!(c.declared, "a user method has no builtin purity: {c:?}");
                    let writes = trait_ == "loud" || kind == "dynamic";
                    assert_eq!(c.owned, writes, "ownership: {c:?}");
                    assert_eq!(
                        c.inliner, c.owned,
                        "the inliner reads resolved effects: {c:?}"
                    );
                }
            }
        }
    }
    let builtin: Vec<_> = calls
        .iter()
        .filter(|c| c.caller.ends_with("probe_builtin"))
        .collect();
    assert_eq!(builtin.len(), 7, "{builtin:?}");
    for c in builtin {
        assert!(
            !c.declared && !c.owned && !c.inliner,
            "scalar purity: {c:?}"
        );
    }
}

#[test]
fn inferred_write_facts_cover_user_calls_and_readonly_escapes() -> Result<(), String> {
    use hd_testkit::stages::{Build, Program, program_wasm};
    for (text, std) in [
        (
            include_str!("../cases/length-facts/user-element-writers-keep-the-list-extent.hd"),
            false,
        ),
        (
            include_str!(
                "../cases/length-facts/borrowed-results-and-addresses-expose-the-shape.hd"
            ),
            true,
        ),
    ] {
        let program = Program::new(text)?;
        arm_call_effects();
        let compiled = program_wasm(
            &program,
            Build {
                release: true,
                std,
                ..Build::default()
            },
        );
        let calls = take_call_effects();
        compiled?;
        let observed = |method: &str| {
            let selected: Vec<_> = calls
                .iter()
                .filter(|call| call.method.rsplit(['.', '/']).next() == Some(method))
                .collect();
            assert!(!selected.is_empty(), "missing {method}: {calls:?}");
            selected
        };
        if std {
            for call in observed("address_of") {
                assert!(!call.owned, "an address read does not write: {call:?}");
            }
            for call in observed("borrowed") {
                assert!(!call.owned, "a returned loan does not write: {call:?}");
            }
        } else {
            for method in ["exchange", "forwarded", "first"] {
                for call in observed(method) {
                    assert!(call.owned, "an element store writes: {call:?}");
                }
            }
        }
    }
    Ok(())
}

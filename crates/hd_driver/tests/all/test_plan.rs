//! `Goal::Tests` (`docs/compiler/engines-and-test-runner.md` §19.1, §19.2): the test plan
//! lists the cases in content order with their exports, a second run is
//! warm (no module checked), and the serial and pool executors build the
//! same program. `--filter` is the stage case `test-plan/filter-selects-by-name`.

use hd_base::SliceSort;
use hd_cache::CacheStore;
use hd_driver::{ChunkPrice, Executor, Goal, Host, Output, build};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use std::fmt::Write;

const MATH: &str = include_str!("programs/test_plan/math.hd");

const TEXT: &str = include_str!("programs/test_plan/text.hd");

const UNIT: &str = include_str!("programs/test_plan/unit.hd");

fn sources() -> MemorySources {
    let mut s = MemorySources::default();
    s.insert("math.hd", MATH);
    s.insert("text.hd", TEXT);
    s
}

fn run(store: &dyn CacheStore, executor: Executor) -> Output {
    let src = sources();
    let host = Host {
        executor,
        ..hd_testkit::serial_host(&src, store)
    };
    build(
        &host,
        "app",
        &Goal::Tests {
            module: None,
            filter: None,
        },
    )
}

/// A listed case: module, name, line and exports.
type Listed<'a> = (&'a str, &'a str, u32, Option<(u32, u32)>);

const SERIAL: Executor = Executor::Serial(SerialOrder::Priority);

#[test]
fn lists_cases_in_content_order_with_their_exports() {
    let out = run(&hd_testkit::warm_std_store(), SERIAL);
    assert!(out.diags.is_empty(), "{}", out.render());
    let got: Vec<Listed<'_>> = out
        .tests
        .iter()
        .map(|c| (c.module.as_str(), c.name.as_str(), c.line, c.run))
        .collect();
    assert_eq!(
        got,
        [
            ("app.math", "adds", 6, Some((0, 0))),
            ("app.math", "skips", 9, None),
            ("app.math", "times out", 12, Some((1, 0))),
            ("app.text", "compares", 4, Some((2, 1))),
        ]
    );
    assert_eq!(out.tests[1].ignore.as_deref(), Some("slow"));
    // A `timeout` runs: the runner checks it (`std-testing.runner.timeout`).
    assert_eq!(out.tests[2].ignore, None);
    assert!(out.wasm.is_some());
}

/// The skim, which knows where the lines of a file with test cases end, looks
/// for the names of the registration functions.
#[test]
fn a_case_of_a_renamed_registration_function_is_listed_on_its_line() {
    let mut sources = MemorySources::default();
    sources.insert(
        "a.hd",
        "use std.testing.{it as case}\n\ntests:\n    case(\"holds\"):\n        assert(true)\n",
    );
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let out = build(&host, "app", &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    let got: Vec<_> = (out.tests.iter())
        .map(|c| (c.name.as_str(), c.line, c.run))
        .collect();
    assert_eq!(got, [("holds", 4, Some((0, 0)))]);
}

/// A comment edit keeps the `check` entries, and each case's line follows
/// the edit.
#[test]
fn a_comment_edit_moves_case_lines_without_a_recheck() {
    let store = hd_testkit::warm_std_store();
    let cold = run(&store, SERIAL);
    let mut src = sources();
    src.insert(
        "math.hd",
        &MATH.replace("tests:\n", "# cases\n\ntests:\n    # first\n"),
    );
    let host = Host {
        executor: SERIAL,
        ..hd_testkit::serial_host(&src, &store)
    };
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let warm = build(&host, "app", &goal);
    assert!(
        !warm
            .counters
            .modules_checked
            .iter()
            .any(|m| m.starts_with("app.")),
        "{:?}",
        warm.counters.modules_checked
    );
    let lines = |o: &Output| o.tests.iter().map(|c| c.line).collect::<Vec<_>>();
    assert_eq!(lines(&cold), [6, 9, 12, 4]);
    assert_eq!(lines(&warm), [9, 12, 15, 4]);
    assert_eq!(warm.wasm, cold.wasm);
}

#[test]
fn a_second_run_is_warm_and_executors_agree() {
    let store = hd_testkit::warm_std_store();
    let cold = run(&store, SERIAL);
    let warm = run(&store, SERIAL);
    assert!(
        !warm
            .counters
            .modules_checked
            .iter()
            .any(|m| m.starts_with("app.")),
        "{:?}",
        warm.counters.modules_checked
    );
    assert_eq!(warm.wasm, cold.wasm);
    assert_eq!(warm.tests, cold.tests);
    let pool = run(&hd_testkit::warm_std_store(), Executor::Pool(4));
    assert_eq!(pool.wasm, cold.wasm);
    assert_eq!(pool.tests, cold.tests);
}

/// Dropping a case's `ignore` changes no body's TIR, but the case now
/// runs: the program links again with an export for it (#316).
#[test]
fn an_ignore_edit_relinks() {
    let store = hd_testkit::warm_std_store();
    let cold = run(&store, SERIAL);
    assert_eq!(cold.tests[1].run, None);
    let mut src = sources();
    src.insert(
        "math.hd",
        &MATH.replace("it(\"skips\", ignore=\"slow\")", "it(\"skips\")"),
    );
    let host = Host {
        executor: SERIAL,
        ..hd_testkit::serial_host(&src, &store)
    };
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let warm = build(&host, "app", &goal);
    assert_eq!(warm.counters.miss("link"), 1);
    assert_eq!(warm.tests[1].run, Some((1, 0)));
}

/// The exported functions, the defined functions and the most arms of any
/// one function's `br_table`s of a test program with `k` cases in one
/// module and one in another (#1902's generator).
fn entry_counts(k: usize) -> (Vec<String>, u32, usize) {
    let mut main = String::from(
        "use std.testing.assert_equal\n\nfn edit_me(x: i32) -> i32: x * 3 + 1\n\ntests:\n",
    );
    for i in 0..k {
        writeln!(
            main,
            "    it(\"case {i}\"):\n        assert_equal(edit_me(+{i}), +{i} * 3 + 1)"
        )
        .unwrap();
    }
    let mut src = MemorySources::default();
    src.insert("main.hd", &main);
    src.insert("text.hd", TEXT);
    let store = hd_testkit::warm_std_store();
    let host = Host {
        executor: SERIAL,
        ..hd_testkit::serial_host(&src, &store)
    };
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let out = build(&host, "app", &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    assert_eq!(out.tests.len(), k + 1);
    assert_eq!(out.tests[k].run, Some((u32::try_from(k).unwrap(), 1)));
    shape(out)
}

/// A test program's exported functions, its defined functions and the
/// most arms of any one function's `br_table`s.
fn shape(out: Output) -> (Vec<String>, u32, usize) {
    let wasm = out.wasm.expect("a test program");
    wasmparser::validate(&wasm).expect("a valid module");
    let mut exports = Vec::new();
    let mut functions = 0;
    let mut widest = 0;
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.expect("payload") {
            wasmparser::Payload::ExportSection(r) => {
                for e in r {
                    let e = e.expect("export");
                    if e.kind == wasmparser::ExternalKind::Func {
                        exports.push(e.name.to_owned());
                    }
                }
            }
            wasmparser::Payload::FunctionSection(r) => functions = r.count(),
            wasmparser::Payload::CodeSectionEntry(body) => {
                let mut ops = body.get_operators_reader().expect("operators");
                let mut arms = 0;
                while !ops.eof() {
                    if let wasmparser::Operator::BrTable { targets } = ops.read().expect("op") {
                        arms += usize::try_from(targets.len()).unwrap();
                    }
                }
                widest = widest.max(arms);
            }
            _ => {}
        }
    }
    exports.sort_stable();
    (exports, functions, widest)
}

/// `ARMS` of `selfhost/src/emit/rt/entry.hd`.
const DISPATCH_ARMS: usize = 256;

/// An engine that builds each instance's exports, and its functions, per
/// instantiate does constant export work per case: a test program
/// exports two entries however many cases it has, which dispatch by
/// number, and each case adds one function, its body (#1902). The
/// dispatch splits into functions of at most [`DISPATCH_ARMS`]
/// arms, one per run of 256 cases here, so no one function grows with the
/// cases, which an engine's optimizing compile is superlinear in (#2049).
/// The unit dispatch of `hd.test.init` splits as the case dispatch does:
/// a package of more units than [`DISPATCH_ARMS`], each with an
/// init, has no function of more arms, in a release link too, whose walk
/// over the parts leaves out the inits that do nothing.
#[test]
fn a_test_program_splits_its_unit_init_dispatch() {
    let arms = DISPATCH_ARMS;
    let mut src = MemorySources::default();
    for i in 0..=arms {
        src.insert(&format!("u{i}/m.hd"), &UNIT.replace("UNIT", &i.to_string()));
    }
    let store = hd_testkit::warm_std_store();
    let host = Host {
        executor: SERIAL,
        ..hd_testkit::serial_host(&src, &store)
    };
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    // Optimized, where the link drops quiet inits from each part.
    let packages = hd_driver::Packages {
        build_profile: hd_driver::BuildProfile::Release,
        level: hd_driver::OptLevel::Optimized,
        ..hd_driver::Packages::default()
    };
    let out = hd_driver::build_packages(&host, "app", &packages, &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    assert_eq!(out.tests.len(), arms + 1);
    let (exports, _, widest) = shape(out);
    assert_eq!(exports, ["hd.test", "hd.test.init"]);
    assert!(widest <= arms, "{widest} arms over {} units", arms + 1);
}

#[test]
fn a_test_program_exports_two_entries_and_a_function_per_case() {
    let arms = DISPATCH_ARMS;
    let (small, at_small, widest_small) = entry_counts(2_000);
    let (large, at_large, widest_large) = entry_counts(20_000);
    assert_eq!(small, ["hd.test", "hd.test.init"]);
    assert_eq!(large, small);
    let parts = |k: u32| k.div_ceil(u32::try_from(arms).unwrap());
    assert_eq!(at_large - at_small, 18_000 + parts(20_000) - parts(2_000));
    assert!(widest_small <= arms, "{widest_small} arms at 2,000 cases");
    assert!(widest_large <= arms, "{widest_large} arms at 20,000 cases");
}

/// A package of `modules` test modules of 20 cases each, every module with
/// five functions of its own that its cases call (#2035's generator).
fn generated(modules: usize) -> MemorySources {
    let mut src = MemorySources::default();
    for m in 0..modules {
        let mut text = String::from("use std.testing.assert_equal\n\n");
        for f in 0..5 {
            writeln!(text, "fn f{f}(x: i32) -> i32: x * {} + {m}", f + 2).unwrap();
        }
        text.push_str("\ntests:\n");
        for c in 0..20 {
            let f = c % 5;
            writeln!(
                text,
                "    it(\"m{m} case {c}\"):\n        assert_equal(f{f}(+{c}), +{c} * {} + {m})",
                f + 2
            )
            .unwrap();
        }
        src.insert(&format!("m{m}/m.hd"), &text);
    }
    src
}

fn chunked(src: &MemorySources, store: &dyn CacheStore, price: Option<ChunkPrice>) -> Output {
    chunked_with(src, store, price, SERIAL)
}

fn chunked_with(
    src: &MemorySources,
    store: &dyn CacheStore,
    price: Option<ChunkPrice>,
    executor: Executor,
) -> Output {
    let host = Host {
        executor,
        ..hd_testkit::serial_host(src, store)
    };
    let packages = hd_driver::Packages {
        test_chunks: price,
        ..hd_driver::Packages::default()
    };
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let out = hd_driver::build_packages(&host, "app", &packages, &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    out
}

/// A split link appends each report in chunk order, then sorts each list
/// once across the whole program. Repeated names count in every chunk.
#[test]
fn split_link_moves_programs_and_sorts_each_list_once() {
    let src = generated(10);
    let price = Some(ChunkPrice {
        page: 10_000,
        relink: 0,
    });
    let compile = |jobs| {
        chunked_with(
            &src,
            &hd_testkit::warm_std_store(),
            price,
            Executor::Pool(jobs),
        )
    };
    let one = compile(1);
    assert!(one.chunks.len() > 1 && one.chunks.iter().all(|c| !c.is_empty()));
    let expected = &one.counters;
    assert!(!expected.units_emitted.is_empty() && expected.units_emitted.is_sorted());
    for out in [&one, &compile(8), &compile(14)] {
        assert_eq!(out.chunks, one.chunks);
        assert_eq!(out.counters.units_emitted, expected.units_emitted);
        assert_eq!(out.counters.link_sorts, 1, "one sort of the units");
        assert_eq!(out.counters.copied_output_bytes, 0);
    }
}

/// Per running case, the defined functions of the program its fresh
/// instance is made from: its chunk's, or the one program's. Each chunk
/// is a valid module whose cases number from 0, as do its modules' inits.
fn per_instance(out: &Output) -> Vec<u32> {
    let programs: Vec<&[u8]> = match &out.wasm {
        Some(wasm) => vec![wasm],
        None => out.chunks.iter().map(Vec::as_slice).collect(),
    };
    let functions: Vec<u32> = programs
        .iter()
        .map(|wasm| {
            wasmparser::validate(wasm).expect("a valid module");
            let mut n = 0;
            for payload in wasmparser::Parser::new(0).parse_all(wasm) {
                if let wasmparser::Payload::FunctionSection(r) = payload.expect("payload") {
                    n = r.count();
                }
            }
            n
        })
        .collect();
    let mut next = vec![(0u32, 0u32, String::new()); programs.len()];
    let mut work = Vec::new();
    for case in &out.tests {
        let Some((test, init)) = case.run else {
            continue;
        };
        let (case_at, module_at, module) = &mut next[case.chunk as usize];
        assert_eq!(test, *case_at, "{}", case.name);
        *case_at += 1;
        if case.module != *module {
            assert_eq!(init, *module_at, "{}", case.name);
            *module_at += 1;
            module.clone_from(&case.module);
        }
        work.push(functions[case.chunk as usize]);
    }
    work
}

/// The counted per-instance work of #2035: a case's fresh instance pays for
/// its chunk's defined functions, which the price bounds, so at 10 times the
/// cases the most any case pays is the same. One program of 10 times the
/// cases defines about 10 times the functions, and its every case pays for
/// all of them. The price here is small, so the smaller suite splits too.
#[test]
fn per_instance_work_is_the_same_at_ten_times_the_cases() {
    let price = ChunkPrice {
        page: 10_000,
        relink: 0,
    };
    let small = chunked(&generated(10), &hd_testkit::warm_std_store(), Some(price));
    let large_src = generated(100);
    let large = chunked(&large_src, &hd_testkit::warm_std_store(), Some(price));
    let (at_n, at_10n) = (per_instance(&small), per_instance(&large));
    assert_eq!((at_n.len(), at_10n.len()), (200, 2_000));
    let most = |work: &[u32]| work.iter().copied().max().unwrap_or(0);
    assert!(small.chunks.len() > 1, "{} chunks", small.chunks.len());
    assert!(large.chunks.len() > 5 * small.chunks.len());
    assert_eq!(most(&at_10n), most(&at_n));
    let one = per_instance(&chunked(&large_src, &hd_testkit::warm_std_store(), None));
    assert!(
        most(&one) > 8 * most(&at_10n),
        "{} {}",
        most(&one),
        most(&at_10n)
    );
}

/// A suite too small to pay for a chunk is one program at the measured
/// price, as without chunks (4b90a8ff66), and a split program's second
/// build reads its chunks from the link entry without collecting.
#[test]
fn a_small_suite_is_one_program_and_chunks_are_warm() {
    let src = generated(10);
    let out = chunked(
        &src,
        &hd_testkit::warm_std_store(),
        Some(ChunkPrice::MEASURED),
    );
    assert!(out.wasm.is_some() && out.chunks.is_empty());
    assert!(out.tests.iter().all(|c| c.chunk == 0));
    let price = ChunkPrice {
        page: 10_000,
        relink: 0,
    };
    let store = hd_testkit::warm_std_store();
    let cold = chunked(&src, &store, Some(price));
    let warm = chunked(&src, &store, Some(price));
    assert!(cold.chunks.len() > 1);
    assert_eq!(warm.counters.miss("link"), 0);
    assert_eq!(warm.chunks, cold.chunks);
    assert_eq!(warm.tests, cold.tests);
}

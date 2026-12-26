//! Generated complexity guards for #1531 whose counts need the driver: its
//! caches, its REPL session and the questions a stage asks it. A cost that
//! `hd`'s own work counters show is held by the scale check
//! (`tools/src/metrics_scale.hd`).

use std::fmt::Write as _;

use hd_driver::{Goal, Output, Packages, build, build_packages};
use hd_project::MemorySources;
use hd_testkit::programs::{bound_dispatch_impls, generic_nest, trait_value_dispatch_impls};

fn compile(source: &str, goal: &Goal) -> Output {
    compile_with(source, goal, &Packages::default())
}

fn compile_with(source: &str, goal: &Goal, packages: &Packages<'_>) -> Output {
    compile_in(MemorySources::default(), source, goal, packages)
}

fn compile_in(
    mut src: MemorySources,
    source: &str,
    goal: &Goal,
    packages: &Packages<'_>,
) -> Output {
    src.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    build_packages(&host, "app", packages, goal)
}

/// Runs `run` on a thread with a test thread's default stack, 2 MiB.
fn on_test_stack(run: impl FnOnce() + Send + 'static) {
    on_stack(2 << 20, run);
}

fn on_stack(bytes: usize, run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(bytes)
        .spawn(run)
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// A tuple doubled through `n` aliases (`type D1 = (D0, D0)`) over the
/// empty tuple, so its `2^n` parts take no storage, built level by level
/// and passed through a function: a generic one at `D{n}` when `generic`,
/// else a plain one. The source grows linearly in `n`.
fn doubled_through_aliases(n: usize, generic: bool) -> String {
    let mut s = String::from("type D0 = ()\n");
    for i in 1..=n {
        let _ = writeln!(s, "type D{i} = (D{p}, D{p})", p = i - 1);
    }
    s.push_str("\nfn make0() -> D0: ()\n");
    for i in 1..=n {
        let _ = write!(
            s,
            "fn make{i}() -> D{i}:\n    let h = make{p}()\n    (h, h)\n",
            p = i - 1
        );
    }
    if generic {
        s.push_str("\nfn hold[T](x: T) -> T: x\n");
    } else {
        let _ = writeln!(s, "\nfn hold(x: D{n}) -> D{n}: x");
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    let v = hold(make{n}())\n    let (a, _) = v\n    println(\"held\")\n"
    );
    s
}

// Driver: the optimizer's stage asks for each declaration once and works a
// type out of its parts' records, each made once: a walk of every part
// took 9 s at depth 24 and did not end at 130. Collection keeps instance
// arguments under `instantiation-too-deep`'s 32 levels, so the generic
// shape runs at 3 and 30.
#[test]
fn stage_questions_do_not_double_with_alias_depth() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let questions = |n: usize, generic: bool| {
            let (out, asked) = hd_driver::work::count_stage_asks(|| {
                compile(&doubled_through_aliases(n, generic), &goal)
            });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            asked
        };
        for (small, large, generic) in [(13, 130, false), (3, 30, true)] {
            // The first build owns std's bodies, which later builds take
            // from the store.
            questions(2, generic);
            let (a, b) = (questions(small, generic), questions(large, generic));
            // Each level adds one type and one function.
            assert!(
                a > 0 && b <= 10 * a,
                "questions at depth {small} and {large} (generic: {generic}): {a} and {b}"
            );
        }
    });
}

// Driver: collection asks for each body past the depth limit by itself, and
// no walk owns one, so a walk begun for it is a job that finds nothing: a
// list nested 64 deep took 11 more for each level past 32 (`list-type-nest`
// of the scale metric).
#[test]
fn a_body_past_the_depth_limit_starts_no_walk() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let questions = |n: usize| {
            let (open, close) = ("List[".repeat(n), "]".repeat(n));
            let (first, last) = ("[".repeat(n), "]".repeat(n));
            let source = format!(
                "pub fn main() -> void $ Console:\n    let xs: {open}i32{close} = {first}1{last}\n    println(\"${{xs.len()}}\")\n"
            );
            let (out, asked) = hd_driver::work::count_stage_asks(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            asked
        };
        questions(2);
        let (a, b) = (questions(40), questions(72));
        assert!(
            a > 0 && b <= a + 32,
            "questions at depth 40 and 72: {a} and {b}"
        );
    });
}

// Checker and driver: #1893, a call through a bound names its dispatch
// set by one key in a body's init facts, and the module's summary lists
// each key's methods once: every body listed every impl method, so the
// summary was quadratic, and at 6,000 impls its `check` entry passed the
// disk cache's entry limit and a no-edit rerun checked everything again.
#[test]
fn bound_dispatch_writes_its_impls_once_per_module() {
    on_test_stack(|| {
        let bytes = |n: usize| {
            let mut src = MemorySources::default();
            src.insert("main.hd", &bound_dispatch_impls(n));
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&src, &store);
            let cold = build(&host, "app", &Goal::Analyze);
            assert!(cold.diags.is_empty(), "{n}: {}", cold.render());
            let written = store.memory().bytes();
            let warm = build(&host, "app", &Goal::Analyze);
            assert!(
                warm.counters.modules_checked.is_empty(),
                "{n}: a rerun with no edit checked {:?}",
                warm.counters.modules_checked
            );
            assert_eq!(
                store.memory().bytes(),
                written,
                "{n}: a rerun wrote entries"
            );
            written
        };
        let (small, large) = (bytes(200), bytes(2_000));
        assert!(
            large <= 12 * small,
            "cache bytes for 200 and 2,000 impls: {small} and {large}"
        );
    });
}

// Checker and driver: #1936, a call through a trait value names its
// dispatch set by one key in each body's init facts, as a call through a
// bound does (`bound_dispatch_names_its_impls_once_per_module`): n
// bodies calling through `&dyn Get` with n impls of `Get` in the module
// store n keys, not n^2 methods, and the summary lists the key's methods
// once.
#[test]
fn trait_value_dispatch_writes_its_impls_once_per_module() {
    on_test_stack(|| {
        let bytes = |n: usize| {
            let mut src = MemorySources::default();
            src.insert("main.hd", &trait_value_dispatch_impls(n));
            let store = hd_testkit::warm_std_store();
            let host = hd_testkit::serial_host(&src, &store);
            let out = build(&host, "app", &Goal::Analyze);
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            store.memory().bytes()
        };
        let (small, large) = (bytes(200), bytes(2_000));
        assert!(
            large <= 12 * small,
            "cache bytes for 200 and 2,000 impls: {small} and {large}"
        );
    });
}

// Driver: #3342, the declarations a body's or a unit's fingerprint names
// were found by a walk of its types, with a visited set of its own. The
// instance of `wrap` at level i names `W^i`, so each walk went i deep:
// O(depth^2) type visits. Now each type's set is made once for the run,
// from its parts' sets. `selfhost/src/mono/unit_facts.hd` counts the
// closures that a unit's types reach the same way.
#[test]
fn generic_nest_fingerprints_visit_each_type_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |n: usize| {
            let (out, decls) =
                hd_driver::work::count_type_def_visits(|| compile(&generic_nest(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            decls
        };
        // Depth 1 warms what the run's caches keep; no other test builds
        // these programs, so each is built for the first time.
        work(1);
        let base = work(4);
        let (small, large) = (work(7) - base, work(28) - base);
        // 24 levels over the base against 3: 8x when linear, 64x when each
        // level walks the levels below it. A set per walk visited 30 and 789
        // types; it is one per level now.
        assert!(
            small > 0 && large <= 10 * small,
            "types visited at depth 7 and 28 over 4: {small} and {large}"
        );
    });
}

// Driver (#2841): a REPL session's next input is built alone, its
// earlier inputs read from the session. Each input used to build and own
// every earlier one again, keyed on the whole program's declarations, so
// input n checked and owned n modules and wrote their owned forms: the
// REPL's memory and cache grew with the square of its inputs.
#[test]
fn a_repl_input_builds_only_itself_however_many_inputs_came_before() {
    on_test_stack(|| {
        let mut src = MemorySources::named("repl-alone");
        let store = crate::warm_store();
        let mut session = hd_driver::Session::linked();
        // The modules checked and the bodies owned by each input's build.
        let mut work = Vec::new();
        for n in 1..=60_u32 {
            let text = if n % 2 == 1 {
                format!("w{n} := +{n}\n")
            } else {
                format!("w{} + 1\n", n - 1)
            };
            src.insert(&hd_project::repl_file(n), &text);
            let host = hd_testkit::serial_host(&src, &store);
            let packages = Packages {
                session: Some(&session),
                inputs_from: Some(n),
                ..Packages::default()
            };
            let mut out = build_packages(&host, "app", &packages, &Goal::ReplInput { input: n });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            let repl = |paths: &[String]| paths.iter().filter(|p| p.contains("$repl")).count();
            work.push((
                repl(&out.counters.modules_checked),
                repl(&out.counters.bodies_owned),
            ));
            session.add(out.session_added.take().expect("a linked input"));
        }
        // Each input checks and owns its own module's body only: at the
        // 60th input as at the 2nd.
        for (n, &(checked, owned)) in work.iter().enumerate().skip(1) {
            assert!(
                checked <= 1 && owned <= 1,
                "input {}: {checked} modules checked, {owned} bodies owned",
                n + 1
            );
        }
    });
}

// Driver (#3265): a run with a query (`hd lsp`, the REPL's Tab) answers it
// from the checks and stops before Collect, so it emits, links and adds to
// the session nothing; the same input built without a query still does.
#[test]
fn a_repl_input_built_for_a_query_emits_nothing() {
    on_test_stack(|| {
        let mut src = MemorySources::named("repl-query");
        let store = crate::warm_store();
        let mut session = hd_driver::Session::linked();
        src.insert(&hd_project::repl_file(1), "w1 := +1\n");
        src.insert(&hd_project::repl_file(2), "w1 + 1\n");
        let host = hd_testkit::serial_host(&src, &store);
        let run = |session: &hd_driver::Session, n: u32, query: Option<hd_driver::ide::Query>| {
            let packages = Packages {
                session: Some(session),
                inputs_from: Some(n),
                query,
                ..Packages::default()
            };
            let out = build_packages(&host, "app", &packages, &Goal::ReplInput { input: n });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            out
        };
        let mut first = run(&session, 1, None);
        session.add(first.session_added.take().expect("a linked input"));
        let query = hd_driver::ide::Query {
            file: hd_project::repl_file(2),
            offset: 1,
            ask: hd_driver::ide::Ask::Complete,
        };
        let asked = run(&session, 2, Some(query));
        assert!(asked.editor.is_some(), "the query is answered");
        assert!(asked.wasm.is_none(), "a query run links no program");
        assert!(
            asked.counters.units_emitted.is_empty(),
            "{:?}",
            asked.counters.units_emitted
        );
        assert!(asked.session_added.is_none(), "a query run adds no input");
        let built = run(&session, 2, None);
        assert!(built.wasm.is_some(), "the input still builds");
        assert!(built.session_added.is_some(), "and joins the session");
    });
}

// #2112: every local reference used to start another whole-body solve
// after each 64 owners. Match the scale metric's trait-items shape.
fn trait_item_cells(n: usize) -> String {
    let mut source = String::new();
    for i in 0..n {
        let _ = write!(
            source,
            "trait T{i}:\n    fn m{i}(&self) -> i32\n\nstruct S{i}:\n    a: i32\n\nimpl T{i} for S{i}:\n    fn m{i}(&self) -> i32: self.a\n\n"
        );
    }
    source.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let _ = write!(
            source,
            "    s{i} := S{i} {{ a: +1 }}\n    t = t + s{i}.m{i}()\n"
        );
    }
    source.push_str("    println(\"$t\")\n");
    source
}

#[test]
fn stage_questions_grow_linearly_with_frame_locals() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let questions = |n| {
            let (out, asked) =
                hd_driver::work::count_stage_asks(|| compile(&trait_item_cells(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            asked
        };
        questions(1); // Warm std's bodies, as in the scale metric.
        let (small, large) = (questions(500), questions(2000));
        eprintln!("frame local questions: 500={small}, 2000={large}");
        assert!(
            small > 0 && large <= 5 * small,
            "4x the locals must ask at most 5x the questions: {small} -> {large}"
        );
    });
}

// Emission: #2686, the short-loan root search finds the one store of a
// local from the body's uses, not by scanning the body per local.
fn list_lookups(n: usize) -> String {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all/programs/pathological");
    let template =
        std::fs::read_to_string(root.join("list_lookups.hd")).expect("short-root template");
    let step = std::fs::read_to_string(root.join("list_lookup_step.hd")).expect("short-root step");
    template.replace("__LOOKUPS__", &step.repeat(n))
}

// This is deliberately a std module: ptr_ref is std-only and the guard
// measures its real HD lowering, not a constructed Rust IR instruction.
fn compile_short_root(source: &str) -> Output {
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt_tests/stage_case.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    build_packages(
        &host,
        "std",
        &Packages {
            level: hd_driver::OptLevel::Optimized,
            build_profile: hd_driver::BuildProfile::Release,
            std_leaf: Some("rt_tests/stage_case.hd"),
            ..Packages::default()
        },
        &Goal::Program {
            entry: "rt_tests.stage_case".into(),
        },
    )
}

#[test]
fn short_loans_of_many_lookups_emit_in_linear_steps() {
    on_test_stack(|| {
        compile_short_root(&list_lookups(2));
        let mut base = 0;
        for n in [250, 1_000] {
            let (out, work) =
                hd_wasm::work::count_emission(|| compile_short_root(&list_lookups(n)));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            eprintln!("short roots: {n} lookups, {work} steps");
            if base == 0 {
                base = work;
            }
            assert!(
                base > 0 && work <= base * (n as u64 / 250) * 5 / 4,
                "emission steps for 250 and {n}: {base}, {work}"
            );
        }
    });
}

/// #2625: a user file is lexed once per run, not once by its skim and again
/// by its parse. What else the run lexes is the same at both sizes once the
/// shared store holds std's entries, so the bytes lexed grow by exactly
/// the bytes the file grew by.
#[test]
fn user_file_is_lexed_once_per_run() {
    /// The program with its one assignment line repeated `lines` times.
    fn straight(lines: usize) -> String {
        let program = include_str!("programs/lexed_once/main.hd");
        let line = "    a = a + b + a + b\n";
        // ruled out: a missing line; main.hd holds it once.
        let (head, tail) = program.split_once(line).expect("the repeated line");
        format!("{head}{}{tail}", line.repeat(lines))
    }
    let lexed = |lines| {
        let source = straight(lines);
        let (out, bytes) = hd_syntax::work::count_lexed_bytes(|| compile(&source, &Goal::Analyze));
        assert!(out.diags.is_empty(), "{lines}: {}", out.render());
        (source.len() as u64, bytes)
    };
    // The process's first build may parse std into the store.
    lexed(500);
    let (small_len, small) = lexed(500);
    let (large_len, large) = lexed(5000);
    assert!(
        small >= small_len,
        "the file is lexed: {small} of {small_len}"
    );
    assert_eq!(
        large - small,
        large_len - small_len,
        "bytes lexed grow once per source byte"
    );
}

/// Repeating one call asks the driver nothing more: a body's job asks for
/// each distinct callee once (#3345).
#[test]
fn a_repeated_trait_call_asks_the_driver_nothing_more() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let measure = |n| {
            let source = include_str!("ownership_targets.hd")
                .replace("    # calls\n", &"    t = t + s.m()\n".repeat(n));
            let (out, asks) = hd_driver::work::count_stage_asks(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            asks
        };
        measure(1);
        let (small, large) = (measure(10), measure(1000));
        assert!(small > 0);
        assert_eq!(small, large, "questions for 10 and 1,000 calls");
    });
}

/// A program's positions find an item's module with one probe of their
/// module index, however many modules it has (#3342): at 8 and at 32
/// modules, naming each module's function costs at most two probes
/// (its module, then its package's root module).
#[test]
fn positions_find_an_items_module_in_a_probe_or_two() {
    for n in [8, 32] {
        let mut src = MemorySources::default();
        let mut main = String::new();
        for k in 0..n {
            let mut module = String::new();
            let _ = writeln!(module, "pub fn f{k}() -> i32:");
            let _ = writeln!(module, "    {k}");
            src.insert(&format!("m{k}.hd"), &module);
            let _ = writeln!(main, "use pkg.m{k}.{{f{k}}}");
        }
        main += "pub fn main() -> void $ Console:\n";
        for k in 0..n {
            let _ = writeln!(main, "    println(f{k}())");
        }
        src.insert("main.hd", &main);
        let store = hd_testkit::warm_std_store();
        let host = hd_testkit::serial_host(&src, &store);
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = build_packages(&host, "own", &Packages::default(), &goal);
        assert!(out.wasm.is_some(), "{}", out.render());
        let mut pool = hd_driver::PositionPool::default();
        let positions = out.positions(&mut pool);
        let (names, probes) = hd_driver::work::count_position_module_probes(|| {
            (0..n)
                .map(|k| positions.name(&format!("own/m{k}/f{k}")))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            names[n - 1],
            format!("own.m{}.f{}", n - 1, n - 1),
            "n = {n}"
        );
        assert!(probes <= 2 * n as u64, "n = {n}: {probes} probes");
    }
}

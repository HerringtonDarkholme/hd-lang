//! Generated complexity guards for #1531 whose counts need the driver: its
//! caches, its REPL session and the questions a stage asks it. A cost that
//! `hd`'s own work counters show is held by the scale check
//! (`tools/src/metrics_scale.hd`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::Hash128;
use hd_driver::{Goal, Output, Packages, build_packages};
use hd_project::{MemorySources, SourceEntry, SourceSet};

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
    // A package of its own: a build takes the last collection of a package's
    // program again, and other tests that build beside it would be that last.
    let package = format!("app{:x}", hd_base::hash128(source.as_bytes()).0);
    build_packages(&host, &package, packages, goal)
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

/// A source set that counts the files read through it.
struct Counted {
    files: MemorySources,
    reads: AtomicUsize,
}

impl SourceSet for Counted {
    fn list(&self) -> Vec<SourceEntry> {
        self.files.list()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.files.read(path)
    }
    fn identity(&self) -> Option<Hash128> {
        self.files.identity()
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        self.files.detach()
    }
}

/// A session of `inputs` REPL inputs, each a binding then a read of it,
/// as the `long-session` metric types them, with input `inputs + 1`
/// reading the first and the last binding. Returns what that input's
/// build reads: the sources it reads and the earlier inputs it lists.
fn next_input_reads(inputs: u32) -> (usize, usize) {
    let mut sources = Counted {
        files: MemorySources::named(&format!("repl-long-{inputs}")),
        reads: AtomicUsize::new(0),
    };
    let text = |n: u32| {
        if n % 2 == 1 {
            format!("w{n} := {}\n", 1_000_000 + n)
        } else {
            format!("w{}\n", n - 1)
        }
    };
    for n in 1..=inputs {
        sources.files.insert(&hd_project::repl_file(n), &text(n));
    }
    let store = crate::warm_store();
    // The session so far, as a reload makes it: one build of every input.
    let linked = hd_driver::Session::linked();
    let rebuilt = build_packages(
        &hd_testkit::serial_host(&sources, &store),
        "app",
        &Packages {
            session: Some(&linked),
            inputs_from: Some(1),
            ..Packages::default()
        },
        &Goal::ReplInput { input: inputs },
    );
    assert!(!rebuilt.diags.has_errors(), "{}", rebuilt.render());
    let mut session = hd_driver::Session::linked();
    session.add(rebuilt.session_added.expect("the session's entries"));
    let next = inputs + 1;
    let last = inputs - 1;
    sources
        .files
        .insert(&hd_project::repl_file(next), &format!("w{last} + w1\n"));
    sources.reads.store(0, Ordering::Relaxed);
    let out = build_packages(
        &hd_testkit::serial_host(&sources, &store),
        "app",
        &Packages {
            session: Some(&session),
            inputs_from: Some(next),
            ..Packages::default()
        },
        &Goal::ReplInput { input: next },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some(), "input {next} links");
    let listed = (out.files.iter())
        .filter(|f| hd_project::repl_input(f).is_some())
        .count();
    (sources.reads.load(Ordering::Relaxed), listed)
}

/// #2841: the build of a REPL session's next input resolves its names in
/// the session's name table and lists only the earlier inputs it reaches,
/// so it reads as many sources and lists as many inputs after 1,000
/// inputs as after 100: itself and the two inputs it names.
#[test]
fn a_repl_input_build_reads_as_much_after_1000_inputs_as_after_100() {
    let (short, long) = (next_input_reads(100), next_input_reads(1_000));
    assert_eq!(short.1, 3, "the input and the two it names");
    assert_eq!(short, long, "100 and 1,000 inputs");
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
                hd_driver::wasm::work::count_emission(|| compile_short_root(&list_lookups(n)));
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
        let (out, bytes) =
            hd_base::syntax::work::count_lexed_bytes(|| compile(&source, &Goal::Analyze));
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

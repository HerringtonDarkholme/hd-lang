//! Generated complexity guards for #1531 whose counts need the driver: its
//! caches, its REPL session and the questions a stage asks it. A cost that
//! `hd`'s own work counters show is held by the scale check
//! (`tools/src/metrics_scale.hd`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::Hash128;
use hd_driver::{Goal, Packages, build_packages};
use hd_project::{MemorySources, SourceEntry, SourceSet};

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

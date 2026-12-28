//! Cost Model (.agents/skills/shared-rules.md): a warm `hd check` with
//! nothing changed reads no source file through the source provider, at
//! any package size, and one after editing k files reads those k
//! (`crates/hd_cache/DESIGN.md` §5.5, #1503). The work report counts neither
//! the reads of source files nor the bytes of entries, so these stay here;
//! `stat_manifest.hd` of `hd_command` has what a warm check sees.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::Hash128;
use hd_cache::OverlayStore;
use hd_driver::{CheckOutput, Goal, Output, Packages, build_packages};
use hd_project::{MemorySources, SourceEntry, SourceSet};
use hd_testkit::CountingStore;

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

/// A package of `modules` modules besides `main`, each with one function;
/// `name` keeps its last-run record apart from other tests'.
fn package(name: &str, modules: usize) -> Counted {
    let mut files = MemorySources::named(name);
    files.insert("src/main.hd", "pub fn main() -> void:\n    pass\n");
    for i in 0..modules {
        files.insert(&format!("src/m{i}.hd"), &module(i, i));
    }
    Counted {
        files,
        reads: AtomicUsize::new(0),
    }
}

fn module(i: usize, value: usize) -> String {
    format!("pub fn value{i}() -> i32: {value}\n")
}

/// `hd check` of `sources`, its reads counted from zero.
fn check(sources: &Counted) -> Output {
    run(sources, &Goal::Analyze)
}

/// A run of `goal` over `sources`, its reads counted from zero.
fn run(sources: &Counted, goal: &Goal) -> Output {
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(sources, &store);
    sources.reads.store(0, Ordering::Relaxed);
    build_packages(&host, "app", &Packages::default(), goal)
}

/// The files a clean `hd check` of `sources` reads.
fn reads(sources: &Counted) -> usize {
    let out = check(sources);
    assert!(out.diags.is_empty(), "{}", out.render());
    sources.reads.load(Ordering::Relaxed)
}

#[test]
fn a_warm_no_change_check_reads_no_source_file_at_ten_times_the_modules() {
    for modules in [20, 200] {
        let sources = package(&format!("warm-{modules}"), modules);
        assert_eq!(reads(&sources), modules + 1, "cold, {modules} modules");
        assert_eq!(reads(&sources), 0, "warm, {modules} modules");
    }
}

#[test]
fn a_warm_no_change_build_reads_no_source_file_at_ten_times_the_modules() {
    let build = Goal::Program {
        entry: "main".to_owned(),
    };
    for modules in [20, 200] {
        let sources = package(&format!("build-{modules}"), modules);
        let cold = run(&sources, &build);
        assert!(cold.wasm.is_some(), "{}", cold.render());
        let warm = run(&sources, &build);
        assert!(warm.wasm.is_some(), "{}", warm.render());
        assert_eq!(
            sources.reads.load(Ordering::Relaxed),
            0,
            "warm, {modules} modules"
        );
    }
}

#[test]
fn a_warm_no_change_test_build_reads_no_source_file() {
    let tests = Goal::Tests {
        module: None,
        filter: None,
    };
    let mut sources = package("tests", 20);
    sources.files.insert(
        "src/m0.hd",
        "pub fn value0() -> i32: 0\n\ntests:\n    it(\"zero\"):\n        assert(value0() == 0)\n",
    );
    let cold = run(&sources, &tests);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    let warm = run(&sources, &tests);
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert_eq!(sources.reads.load(Ordering::Relaxed), 0);
}

#[test]
fn a_check_after_editing_k_files_reads_those_k_at_ten_times_the_modules() {
    for modules in [20, 200] {
        let mut sources = package(&format!("edit-{modules}"), modules);
        sources
            .files
            .insert("src/gone/y.hd", "pub fn y() -> i32: 1\n");
        reads(&sources);
        // Two body edits, an added file and a deleted one. A file in a
        // unit of its own changes no other unit's interface, so no
        // other module is checked again.
        sources.files.insert("src/m0.hd", &module(0, 7));
        sources.files.insert("src/m1.hd", &module(1, 8));
        sources
            .files
            .insert("src/added/x.hd", "pub fn x() -> i32: 1\n");
        sources.files.remove("src/gone/y.hd");
        assert_eq!(reads(&sources), 3, "after 3 edits, {modules} modules");
        assert_eq!(reads(&sources), 0, "warm again, {modules} modules");
    }
}

#[test]
fn a_file_with_the_same_size_and_new_bytes_is_read_and_checked_again() {
    let mut sources = package("same-size", 3);
    reads(&sources);
    // Same path and length: only the stamp tells the bytes apart.
    sources.files.insert("src/m0.hd", &module(0, 9));
    assert_eq!(reads(&sources), 1);
    sources
        .files
        .insert("src/m0.hd", "pub fn value0() -> i32: x\n");
    let out = check(&sources);
    assert!(out.render().contains("src/m0.hd"), "{}", out.render());
    assert_eq!(sources.reads.load(Ordering::Relaxed), 1);
}

/// The lookups and bytes read of a check of `sources` through `store`.
fn lookups(sources: &Counted, store: &CountingStore<OverlayStore<'_>>) -> (usize, usize, Output) {
    store.reset();
    sources.reads.store(0, Ordering::Relaxed);
    let host = hd_testkit::serial_host(sources, store);
    let packages = Packages {
        check_output: CheckOutput::Diagnostics,
        ..Packages::default()
    };
    let out = build_packages(&host, "app", &packages, &Goal::Analyze);
    (store.gets(), store.bytes(), out)
}

/// Checks what warm runs read, as lookups and entry bytes, at 100 and at
/// 1,000 modules: as many lookups, whose bytes grow by the rows of a module.
fn proportional(warm: &[(usize, usize)], what: &str) {
    let [(gets, bytes), (tenfold_gets, tenfold_bytes)] = *warm else {
        unreachable!("two sizes")
    };
    assert_eq!(gets, tenfold_gets, "{what}: 100 and 1,000 modules");
    let grown = tenfold_bytes - bytes;
    assert!(grown <= 900 * 2048, "{what}: {grown} bytes for 900 modules");
}

/// Cost Model (#1510): a warm `hd check` with nothing changed takes each
/// module's row, so it makes as many cache lookups at 1,000 modules as at
/// 100 and reads only the bytes of the rows more.
#[test]
fn a_warm_no_change_check_does_the_same_lookups_at_ten_times_the_modules() {
    let mut warm = Vec::new();
    for modules in [100, 1_000] {
        let store = CountingStore::over(hd_testkit::warm_std_store());
        let mut sources = package(&format!("package-result-{modules}"), modules);
        let (cold, _, out) = lookups(&sources, &store);
        assert!(out.diags.is_empty(), "{}", out.render());
        let (gets, bytes, out) = lookups(&sources, &store);
        assert!(out.diags.is_empty(), "{}", out.render());
        assert_eq!(sources.reads.load(Ordering::Relaxed), 0);
        assert!(gets < cold, "{modules} modules: {gets} of {cold}");
        warm.push((gets, bytes));
        sources
            .files
            .insert("src/m0.hd", "pub fn value0() -> i32: no\n");
        let (_, _, out) = lookups(&sources, &store);
        assert!(out.diags.has_errors(), "the edit is checked");
    }
    proportional(&warm, "a check");
}

/// `package`, with one diagnostic: `m1` returns a name it never binds.
/// The checker reports no warning of its own (a lint run's findings are
/// the linter's tests'), so an error stands for any reported diagnostic.
fn warned(name: &str, modules: usize) -> Counted {
    let mut sources = package(name, modules);
    sources
        .files
        .insert("src/m1.hd", "pub fn value1() -> i32: missing\n");
    sources
}

/// Cost Model (#1510): a warm check whose run reported a diagnostic
/// replays the cold run's diagnostics, byte for byte, from the rows
/// of its modules: as many lookups at 1,000 modules as at 100. Only
/// the report, which gives the diagnostic's line, reads a source: its own.
#[test]
fn a_warm_check_with_a_diagnostic_replays_it_with_the_same_lookups_at_ten_times_the_modules() {
    let mut warm = Vec::new();
    for modules in [100, 1_000] {
        let store = CountingStore::over(hd_testkit::warm_std_store());
        let sources = warned(&format!("warned-{modules}"), modules);
        let (_, _, cold) = lookups(&sources, &store);
        assert!(cold.render().contains("src/m1.hd"), "{}", cold.render());
        let (gets, bytes, out) = lookups(&sources, &store);
        assert_eq!(out.render(), cold.render());
        // The set that outlives the run reads the text of the diagnostic.
        assert_eq!(sources.reads.load(Ordering::Relaxed), 0);
        assert_eq!(out.reports, cold.reports);
        warm.push((gets, bytes));
    }
    proportional(&warm, "a check");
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

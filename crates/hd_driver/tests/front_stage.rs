//! The front stage's instances (`hd_driver::selfhost::Session`): a run on
//! any number of threads parses a file and builds a unit once and gives the
//! same bytes, and a stage with a bug ends it with an internal error that
//! names what it was doing, since nothing stands in for it.
//!
//! A process installs its stages once, so these tests are a binary of their
//! own, whose stage does what the running test chose and writes down what
//! its instances did.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::{CacheStore as _, MemoryStore};
use hd_driver::selfhost::{self, Front, StageRunner, UnitColumns};
use hd_driver::testing::host_op;
use hd_driver::{Executor, Goal, Host, Packages, build_packages};
use hd_project::MemorySources;
use hd_stages::Program;

const NS_PROJECT: u8 = 0;
const NS_PARSE: u8 = 6;
const WORK_STAGE_PARSES: u8 = 18;
const WORK_STAGE_INTERFACES: u8 = 19;

/// What the front stage does wrong.
#[derive(Clone, Copy)]
enum Bug {
    None,
    /// An instance ends at the first interface that starts after six were
    /// built, as a trap ends it.
    TrapsAt7,
    /// It ends once it was asked to parse a file for other
    /// instances and to build std's import index, which it then holds.
    TrapsAtHint,
    /// It gives no column of the file whose text the job asked for.
    GivesNothing,
    Stops,
    /// Each unit's interface names an item of `std.http`, which the package
    /// does not reach.
    OutOfOrder,
    /// The stage sends an unknown host request opcode (`0x55`).
    UnknownRequest,
}

static BUG: Mutex<Bug> = Mutex::new(Bug::None);
/// What the instances of the running build did.
static DONE: Mutex<Vec<Done>> = Mutex::new(Vec::new());
/// How many interfaces the running build started on.
static STARTED: AtomicUsize = AtomicUsize::new(0);
/// One test at a time: they share [`BUG`].
static RUNNING: Mutex<()> = Mutex::new(());

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many instances this process started, which numbers them.
static INSTANCES: AtomicUsize = AtomicUsize::new(0);

struct Buggy;

/// A job of an instance, and how many files it parsed and interfaces of other
/// units it read, and whether it asked for the run's modules.
#[derive(Clone, Default)]
struct Done {
    instance: usize,
    job: String,
    parses: usize,
    interfaces: usize,
    project: bool,
}

/// An instance, by its number, and whether a trap ended it.
struct BuggyFront(Box<dyn Front>, usize, bool);

impl StageRunner for Buggy {
    fn front(&self) -> Result<Box<dyn Front>, String> {
        let stage = &hd_driver::selfhost::embedded().runner;
        let at = INSTANCES.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(BuggyFront(stage.front()?, at, false)))
    }

    fn code(&self) -> Result<Box<dyn Front>, String> {
        unreachable!("no test links")
    }

    fn opt(&self, _: Vec<u8>) -> Result<Box<dyn Front>, String> {
        unreachable!("no test selects `opt`")
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        match program {
            // The unified driver and text-tool stage.
            Program::Driver => hd_driver::selfhost::embedded().runner.tool(program),
            _ => unreachable!("the driver runs no `{}` program", program.name()),
        }
    }
}

impl Front for BuggyFront {
    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let bug = *locked(&BUG);
        if self.2 {
            return Err("the instance is gone".to_owned());
        }
        if job.starts_with(b"graph ") {
            return self.run_loop(bug, job, serve);
        }
        // What the loop starts from: the skims of files with no record.
        let bug = if job.starts_with(b"syntax ") || job.starts_with(b"skim ") {
            Bug::None
        } else {
            bug
        };
        let mut done = self.begins(&job);
        self.2 = traps(bug, &done);
        if self.2 {
            return Err("a trap".to_owned());
        }
        match bug {
            Bug::None | Bug::TrapsAt7 | Bug::TrapsAtHint => {
                let mut trapped = false;
                let ran = self.0.run(job, &mut |request| {
                    let answer = serve(request);
                    done.asked(request, &answer, true);
                    trapped |= request.starts_with(&[host_op::OP_CLAIM_FINISH, NS_PARSE]);
                    answer
                });
                locked(&DONE).push(done);
                if trapped && matches!(bug, Bug::TrapsAtHint) {
                    self.2 = true;
                    return Err("a trap".to_owned());
                }
                ran
            }
            Bug::UnknownRequest => {
                let _ = serve(&[0x55]);
                self.0.run(job, serve)
            }
            Bug::GivesNothing => Ok(UnitColumns::default()),
            Bug::Stops => Err("no job for me".to_owned()),
            Bug::OutOfOrder => {
                let mut ran = self.0.run(job, serve)?;
                if done.job.starts_with("iface ")
                    && let Some(answer) = &mut ran[0]
                {
                    *answer = naming(answer, "std.http");
                }
                Ok(ran)
            }
        }
    }
}

impl Done {
    /// Counts what the job asked for.
    fn asked(&mut self, request: &[u8], answer: &[u8], worker: bool) {
        if request.starts_with(&[host_op::OP_RUNTIME, host_op::RT_WORK_ADD, WORK_STAGE_PARSES]) {
            self.parses += 1;
        } else if request.starts_with(b"source ") {
            self.parses += usize::from(answer.last().is_some_and(|form| *form < 2));
        }
        if worker {
            self.interfaces += usize::from(request.starts_with(&[
                host_op::OP_RUNTIME,
                host_op::RT_WORK_ADD,
                WORK_STAGE_INTERFACES,
            ]));
        }
        self.project |= request.starts_with(&[host_op::OP_KV_GET, NS_PROJECT]);
    }
}

/// Whether the instance ends as `done` starts. Counted as they start: two that
/// end at once would step over the seventh.
fn traps(bug: Bug, done: &Done) -> bool {
    matches!(bug, Bug::TrapsAt7)
        && done.job.starts_with("iface ")
        && STARTED.fetch_add(1, Ordering::Relaxed) == 6
}

impl BuggyFront {
    fn begins(&self, job: &[u8]) -> Done {
        Done {
            instance: self.1,
            job: String::from_utf8_lossy(job).into_owned(),
            ..Done::default()
        }
    }

    /// The loop that names the jobs. On several threads its instance does no
    /// job; on one it does them all, between a `task_begin` and its `task_end`.
    fn run_loop(
        &mut self,
        bug: Bug,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        let mut jr = Reader::new(job.get(10..).unwrap_or_default());
        jr.hash(); // toolchain
        for _ in 0..jr.count() {
            if jr.u8() != 0 {
                jr.hash();
            }
        }
        jr.blob(); // open_blob
        jr.blob(); // about_blob
        jr.u32(); // run_flags
        let alone = jr.u32() <= 1;
        let mut trapped = false;
        let mut done = None::<Done>;
        let mut opening_parses = 0usize;
        let mut inner = std::mem::replace(&mut self.0, Box::new(Gone));
        let mut sent_unknown = false;
        let ran = inner.run(job, &mut |request| {
            if trapped {
                // Nothing reaches the driver from an instance that ended.
                return Vec::new();
            }
            if alone && matches!(bug, Bug::UnknownRequest) && !sent_unknown {
                sent_unknown = true;
                let _ = serve(&[0x55]);
            }
            let answer = serve(request);
            if alone && request.starts_with(&[host_op::OP_RUNTIME, host_op::RT_TASK_BEGIN]) {
                let mut rr = Reader::new(&request[2..]);
                let (task_kind, name) = (rr.str(), rr.str());
                let job_label = if task_kind == "UnitIface" {
                    format!("iface {name}")
                } else {
                    name.to_owned()
                };
                let begun = Done {
                    instance: self.1,
                    job: job_label,
                    ..Done::default()
                };
                trapped = traps(bug, &begun);
                done = Some(begun);
            } else if alone && request.starts_with(&[host_op::OP_RUNTIME, host_op::RT_TASK_END]) {
                locked(&DONE).extend(done.take());
            } else if let Some(done) = &mut done {
                done.asked(request, &answer, false);
            } else if alone
                && request.starts_with(&[
                    host_op::OP_RUNTIME,
                    host_op::RT_WORK_ADD,
                    WORK_STAGE_PARSES,
                ])
            {
                opening_parses += 1;
            }
            answer
        });
        if opening_parses > 0 {
            locked(&DONE).push(Done {
                instance: self.1,
                job: "syntax".to_owned(),
                parses: opening_parses,
                ..Done::default()
            });
        }
        self.0 = inner;
        self.2 = trapped;
        if trapped {
            return Err("a trap".to_owned());
        }
        ran
    }
}

/// What stands for an instance while it runs.
struct Gone;

impl Front for Gone {
    fn run(
        &mut self,
        _: Vec<u8>,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        unreachable!("an instance does one job at a time")
    }
}

/// The answer of an `iface` job (`selfhost/src/front.hd`), whose interface also
/// names the unit `unit`.
fn naming(answer: &[u8], unit: &str) -> Vec<u8> {
    let mut r = Reader::new(answer);
    let mut found = Reader::new(r.blob());
    let mut said = Writer::default();
    said.blob(found.blob());
    said.bytes.extend(digest_naming(found.rest(), unit));
    let mut w = Writer::default();
    w.blob(&said.bytes);
    w.bytes.extend_from_slice(r.rest());
    w.bytes
}

/// Reads what `Parts.write` in `selfhost/src/resolve/parts.hd` wrote.
fn parts(r: &mut Reader<'_>) {
    let count = r.count();
    for _ in 0..count {
        r.hash();
    }
    let mut leads = 0;
    for _ in 0..count {
        leads = r.u32();
    }
    for _ in 0..leads {
        r.u32();
    }
    for _ in 0..r.count() {
        r.u64();
    }
    for _ in 0..r.count() {
        r.str();
        for _ in 0..r.count() {
            r.str();
            r.u32();
        }
    }
    for _ in 0..r.count() {
        r.u64();
        r.u32();
    }
    for _ in 0..r.count() * 2 {
        r.u32();
    }
    r.u32();
}

/// The digest of an interface that also names the unit `unit`
/// (`Digest.write` in `selfhost/src/resolve/digest.hd`).
fn digest_naming(digest: &[u8], unit: &str) -> Vec<u8> {
    let mut r = Reader::new(digest);
    for _ in 0..4 {
        r.hash();
    }
    parts(&mut r);
    for _ in 0..r.count() * 5 {
        r.str();
    }
    r.hash();
    r.u8();
    r.u8();
    // The units of its functions and bindings, and those of its closures.
    for _ in 0..2 {
        for _ in 0..r.count() {
            r.str();
        }
    }
    let before = digest.len() - r.clone().rest().len();
    let mut named: Vec<&str> = (0..r.count()).map(|_| r.str()).collect();
    named.push(unit);
    let mut w = Writer::default();
    w.bytes.extend_from_slice(&digest[..before]);
    w.len_of(&named);
    for text in named {
        w.str(text);
    }
    w.bytes.extend_from_slice(r.rest());
    w.bytes
}

/// What a check gave: its report, its cache entries, and what the
/// instances did.
struct Checked {
    report: String,
    entries: BTreeMap<String, Arc<[u8]>>,
    done: Vec<Done>,
}

/// A check of `sources` from an empty store on `threads` threads, with a
/// stage that has `bug`.
fn check(sources: &MemorySources, threads: usize, bug: Bug) -> Checked {
    let _one = locked(&RUNNING);
    // Refused after the first test, whose runner this one shares.
    let _ = selfhost::install(Arc::new(Buggy), Hash128(1), &[]);
    *locked(&BUG) = bug;
    locked(&DONE).clear();
    STARTED.store(0, Ordering::Relaxed);
    let store = MemoryStore::default();
    // Its import index is the run's to build.
    let std = hd_testkit::fresh_std_library();
    let host = Host {
        executor: Executor::Pool(threads),
        ..Host::serial(&std, sources, &store)
    };
    let out = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
    let entries = (store.drain_new().into_iter())
        .map(|(kind, key)| (format!("{kind:?} {:032x}", key.0), store.get(kind, &key)))
        .map(|(name, bytes)| (name, bytes.expect("an entry it wrote")))
        .collect();
    Checked {
        report: out.render(),
        entries,
        done: std::mem::take(&mut locked(&DONE)),
    }
}

/// What a check of an empty package reports with workers that have `bug`.
fn checked_with(bug: Bug) -> String {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", "");
    let report = check(&sources, 2, bug).report;
    assert!(report.contains("error"), "{report}");
    report
}

/// A package of `groups` groups. Each is a unit of two modules that use
/// each other, and uses two of the groups before it, so that groups are
/// ready at once and most read units of other instances. One declaration
/// does not parse. With `hint`, each names a type no `use` brings in, whose
/// hint reads the whole of std, so that several ask for the index at once.
fn package(groups: usize, hint: bool) -> MemorySources {
    let mut sources = MemorySources::default();
    for k in 0..groups {
        let mut left = format!("use pkg.group{k}.peer.{{Peer{k}}}\n");
        let mut sum = "n".to_owned();
        for before in [k / 2, k / 3].into_iter().filter(|b| *b < k) {
            let _ = writeln!(
                left,
                "use pkg.group{before}.{{call{before} as call{before}_{}}}",
                sum.len()
            );
            let _ = write!(sum, " + call{before}_{}(n)", sum.len());
        }
        let _ = write!(
            left,
            "\n## Group {k}.\npub struct Own{k}:\n    pub peer: Peer{k}\n\n\
             pub fn call{k}(n: i32) -> i32:\n    {sum}\n"
        );
        if k == 5 {
            left.push_str("\npub fn torn[T: Eq](value: T) -> i32:\n    2\n");
        }
        if hint {
            left.push_str("\nfn text(out: StringBuilder) -> void:\n    pass\n");
        }
        // `std` declares no `list`, and std's units read it only where
        // their uses lead to it.
        let missing = if hint { "use std.list\n" } else { "" };
        let right = format!(
            "use pkg.group{k}.{{call{k}}}\n{missing}\npub struct Peer{k}:\n    pub name: string\n\n\
             impl Peer{k}:\n    pub fn size(&self) -> i32:\n        call{k}(1)\n"
        );
        sources.insert(&format!("group{k}/mod.hd"), &left);
        sources.insert(&format!("group{k}/peer.hd"), &right);
    }
    sources.insert("main.hd", "");
    sources
}

/// Both workers start on a file, so either's is the one named.
#[test]
fn a_stage_that_gives_nothing_for_a_file_names_the_file() {
    let report = checked_with(Bug::GivesNothing);
    assert!(
        report.contains("the front stage failed on the job `Parse ")
            && report.contains("`: it gave nothing"),
        "{report}"
    );
}

#[test]
fn a_stage_that_stops_says_why() {
    let report = checked_with(Bug::Stops);
    assert!(
        report.contains("the front stage failed on the job `Parse ")
            && report.contains("`: no job for me"),
        "{report}"
    );
}

/// An unknown host request stops the run as a bug of the stage rather than
/// reading as an empty entry.
#[test]
fn an_unknown_host_request_stops_the_run() {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", "");
    for threads in [1, 2] {
        let checked = check(&sources, threads, Bug::UnknownRequest);
        assert!(
            checked.report.contains("the compiler hit a bug")
                && checked.report.contains("unknown host request opcode 85"),
            "{threads} threads: {}",
            checked.report
        );
    }
}

/// That unit may wait for this one, so the run ends here.
#[test]
fn an_interface_that_names_a_unit_it_does_not_reach_names_both() {
    let report = checked_with(Bug::OutOfOrder);
    let why = "its interface names an item of unit std.http, which it does not use";
    assert!(report.contains(why), "{report}");
    assert!(!report.contains("module-cycle"), "{report}");
}

/// Every number of threads gives the diagnostics, the interfaces and every
/// other cache entry byte for byte, and again on a second run.
#[test]
fn every_number_of_threads_gives_the_same_bytes() {
    let sources = package(24, true);
    let one = check(&sources, 1, Bug::None);
    for code in [
        "syntax-error",
        "add `use std.text.StringBuilder`",
        "module 'std' declares no 'list'",
    ] {
        assert!(one.report.contains(code), "{}", one.report);
    }
    assert!(one.entries.len() > 24);
    for threads in [2, 4, 8, 4, 8] {
        let many = check(&sources, threads, Bug::None);
        assert_eq!(many.report, one.report, "{threads} threads");
        let names = |checked: &Checked| checked.entries.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&many), names(&one), "{threads} threads");
        for (name, bytes) in &one.entries {
            let same = many.entries[name] == *bytes;
            assert!(same, "{name}, {threads} threads");
        }
    }
}

/// One parse per file and one build per unit, at every number of threads.
/// A job of a unit whose instance is at work goes to another instance, which
/// reads the unit's interface. Each instance reads an interface of another's
/// at most once, and asks once what the run says of its modules.
/// So the work is linear in the package. With a hint, one job builds the index
/// of std, which the store keeps from then on. It reads the files of std, and
/// parses those again whose units no job is left of.
#[test]
fn a_file_is_parsed_and_a_unit_built_once_at_every_number_of_threads() {
    // The files parsed and the units built.
    let work = |groups: usize, threads: usize, hint: bool| {
        let done = check(&package(groups, hint), threads, Bug::None).done;
        let mut built = BTreeMap::<&str, usize>::new();
        let mut instances = std::collections::BTreeSet::new();
        let mut told = std::collections::BTreeSet::new();
        for job in &done {
            instances.insert(job.instance);
            assert!(!job.project || told.insert(job.instance), "{}", job.job);
            if let Some(entry) = job.job.strip_prefix("iface ") {
                *built.entry(entry).or_default() += 1;
            }
        }
        assert!(instances.len() <= threads);
        assert!(built.values().all(|n| *n == 1), "{built:?}");
        let read: usize = done.iter().map(|job| job.interfaces).sum();
        assert!(read <= threads * built.len(), "{read} interfaces");
        assert!(threads > 1 || read == 0, "{read} interfaces");
        let parses: usize = done.iter().map(|job| job.parses).sum();
        (parses, built.len())
    };
    for hint in [false, true] {
        let small = work(12, 1, hint);
        let large = work(48, 1, hint);
        // Two files and a unit for each group.
        assert_eq!(large.0 - small.0, 2 * 36);
        assert_eq!(large.1 - small.1, 36);
        // What is left without the groups and `main.hd`.
        let again = if hint { small.0 - (2 * 12 + 1) } else { 0 };
        for threads in [2, 4, 8] {
            for (groups, (parses, built)) in [(12, small), (48, large)] {
                let many = work(groups, threads, hint);
                let parsed = parses..=parses + again;
                assert!(parsed.contains(&many.0), "{threads} threads: {many:?}");
                assert_eq!(many.1, built, "{threads} threads");
            }
        }
    }
}

/// An instance that ends ends the run: one error names the unit it had, and
/// no thread waits for its instance, for a file it was to parse or for the
/// index it was to build.
#[test]
fn an_instance_that_ends_ends_the_run_and_names_the_unit() {
    for threads in [1, 2, 4, 8] {
        let report = check(&package(24, false), threads, Bug::TrapsAt7).report;
        let why = "the front stage failed on the job `UnitIface ";
        assert!(report.contains(why), "{threads} threads: {report}");
        let bugs = report.matches("the compiler hit a bug").count();
        assert_eq!(bugs, 1, "{threads} threads: {report}");
    }
    for threads in [2, 4, 8] {
        let report = check(&package(24, true), threads, Bug::TrapsAtHint).report;
        let why = "the front stage failed on the job `";
        assert!(report.contains(why), "{threads} threads: {report}");
        assert!(report.contains("a trap"), "{threads} threads: {report}");
    }
}

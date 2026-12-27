//! The specification's conformance suite, std's own tests and the examples of
//! the specification and the docs, through the compiler and both engines.
//!
//! The runner is hd (`selfhost/src/conformance`, built as
//! `selfhost/src/bin/conformance_stage.hd`): it chooses the cases, reads their
//! headers, judges what they do, compares the engines and writes the report.
//! This process runs its jobs beside each other, an instance of the runner per
//! case, and answers what each asks: the repository's files, a build of a
//! program, and a run of a built one on Node (`conformance/node.rs`) or
//! Wasmtime (`conformance/wasmtime.rs`).
//!
//! Every indexed case must pass, except a case listed in the root
//! `KNOWN_FAILURES.tsv` for the judging engine. A listed case that passes
//! fails the test too, so the list stays exact. The CLI tier runs in
//! `tools/src/conformance/cli_suite.hd` under the same rule.
//!
//! | Variable | What it does |
//! | --- | --- |
//! | `HD_CONFORMANCE_ONLY=a,b` | takes the cases whose path or rule contains a part, and prints why each other than a pass is none. Only CI (`CI=true`) runs the suite without it, or with it more than half of the suite. It also names std's modules (`std/`, `std-doc/`) and the places of the examples |
//! | `HD_CONFORMANCE_ENGINE` | `node`, the default; `wasmtime`, which runs each program on both engines, fails when they differ, and judges by Wasmtime; `wasmtime-only`. Each engine runs a build made for it (`crates/hd_opt/DESIGN.md` §5, Q3). Both need `--features wasmtime` |
//! | `HD_CONFORMANCE_PIPELINE` | `dev`, the default, or `optimized` |
//! | `HD_CONFORMANCE_CHECKED=1` | builds with the checked runtime (`crates/hd_wasm/DESIGN.md` §23.24): a leak, a double free or a count change on a freed block panics `count-audit` |
//! | `HD_CONFORMANCE_TARGET` | `wasm32`, the default, or `wasm64`, for the cases whose `# fixture-target:` allows it |
//! | `HD_CONFORMANCE_PHASE=runtime` | takes only the cases that run. The others only check, so one mode of CI has them |
//! | `HD_CONFORMANCE_TIER` | `lang` or `std`: takes only that tier's runtime cases, and reports their times |
//! | `HD_CONFORMANCE_SHARD=k/n` | takes the `k`th of `n` parts of those cases. CI's two are measured (`data/conformance-shards.tsv`) |
//! | `HD_CONFORMANCE_DETERMINISM` | builds each program again on the suite's store, once on one thread and once on eight, and fails unless both make the same bytes: `1` for every case, `k/n` for the `k`th of `n` parts by path hash, whatever the shard is, or `warm` for both builds on one thread. Those cases also audit each cache hit, once: the build again does, which hits all that the first one did |
//! | `HD_CONFORMANCE_WASM_DIGEST` | `record` keeps the hash of each module that a case runs, in `target/conformance-wasm-digests-<engine>-<pipeline>.tsv`, and `check` fails on any difference from it, which proves that a refactor leaves the emitted code alone |
//! | `HD_VERIFY` | verifies each body between the stages |
//! | `HD_TEST_TIMINGS=1` | logs each case's time, that of each of its builds by kind of task, and that in Node |
//! | `HD_TEST_JOBS` | the threads, by default one per core up to eight |
//! | `HD_CACHE` | keeps Wasmtime's machine code below it for a later run |
//!
//! Every build verifies the output of the ownership passes
//! (`Packages::verify_own`), in a release build of the tests too, so a pass
//! that leaves a body broken fails its case (#851).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use hd_base::{Hash128, Stage};
use hd_cache::{CacheStore, EntryKind, MemoryStore, SingleFlight};
use hd_diag::Severity;
use hd_driver::{
    CacheVerification, Dependency, EngineTarget, Executor, Goal, Host, NoClock, OptLevel, Output,
    Packages, Reuse, ScenarioHold, WasmTarget, build_packages,
};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use hd_stages::testing::CONFORMANCE;
use hd_testkit::runner::{self, Answer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[path = "conformance/node.rs"]
mod node;

#[cfg(feature = "wasmtime")]
#[path = "conformance/wasmtime.rs"]
mod wasmtime;

/// What the runner asks beside files (`selfhost/src/conformance/suite.hd` says
/// what each holds).
#[derive(Deserialize)]
enum Ask {
    Build { build: Box<Build> },
    Run { run: Run },
    Warm,
    Log { line: String },
    Clock,
    CodeCache,
}

type Files = Vec<(String, String)>;

#[derive(Deserialize)]
struct Build {
    label: String,
    package: String,
    files: Files,
    primary: String,
    deps: Vec<(String, Files)>,
    profile: Option<Vec<String>>,
    goal: Making,
    engine: String,
    target: String,
    optimized: bool,
    checked: bool,
    threads: usize,
    again: Option<usize>,
    audit: bool,
    verify_tir: bool,
    timings: bool,
}

#[derive(Deserialize)]
enum Making {
    Check,
    Program { entry: String },
    Tests { module: String },
    Scenario { entry: String, held: Option<Held> },
}

#[derive(Deserialize)]
struct Held {
    name: String,
    active: bool,
}

#[derive(Deserialize)]
struct Run {
    module: usize,
    engine: String,
    #[cfg_attr(not(feature = "wasmtime"), allow(dead_code))]
    optimized: bool,
    profile: Option<String>,
    work: Work,
}

#[derive(Deserialize)]
enum Work {
    Entry { scenario: Option<String> },
    Tests { cases: Vec<TestCase> },
}

#[derive(Serialize, Deserialize)]
struct TestCase {
    file: String,
    kind: String,
    ignored: bool,
    expect_panic: Option<String>,
    unsupported: Option<String>,
    run: Option<(u32, u32)>,
}

/// What a program wrote, and its status.
struct Ran {
    status: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// The suite's store. Its threads start together on a cold std, so their
/// builds share their misses of the kinds that a build writes soon after it
/// misses them: one build makes such an entry while the others wait for it. A
/// `depfiles` entry is written when its build ends, so it stays out.
type Store = SingleFlight<MemoryStore>;

/// What the builds of one run share.
struct Suite {
    store: Store,
}

/// What one job made so far.
struct Job<'a> {
    suite: &'a Suite,
    started: Instant,
    modules: Vec<Arc<[u8]>>,
    /// By the label of a build: the interfaces that its first one read.
    reuse: BTreeMap<String, Reuse>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

impl Job<'_> {
    fn new(suite: &Suite) -> Job<'_> {
        Job {
            suite,
            started: Instant::now(),
            modules: Vec::new(),
            reuse: BTreeMap::new(),
        }
    }

    fn answer(&mut self, ask: Ask) -> Answer {
        let given = match ask {
            Ask::Build { build } => runner::caught(|| self.build(&build))?,
            Ask::Run { run } => {
                let started = Instant::now();
                let ran = runner::caught(|| self.run(&run))??;
                let mut wrote = u64::try_from(ran.stdout.len())
                    .expect("a length")
                    .to_le_bytes()
                    .to_vec();
                wrote.extend(&ran.stdout);
                wrote.extend(&ran.stderr);
                json!({
                    "status": ran.status,
                    "stdout": String::from_utf8_lossy(&ran.stdout),
                    "stderr": String::from_utf8_lossy(&ran.stderr),
                    "digest": hex(hd_base::hash128(&wrote)),
                    "seconds": started.elapsed().as_secs_f64(),
                })
            }
            Ask::Warm => {
                node::warm();
                Value::Null
            }
            Ask::Log { line } => {
                eprintln!("{line}");
                Value::Null
            }
            Ask::Clock => json!(self.started.elapsed().as_secs_f64()),
            #[cfg(feature = "wasmtime")]
            Ask::CodeCache => return Ok(Some(wasmtime::code_cache_line().into_bytes())),
            #[cfg(not(feature = "wasmtime"))]
            Ask::CodeCache => Value::Null,
        };
        Ok(Some(given.to_string().into_bytes()))
    }

    fn run(&self, run: &Run) -> Result<Ran, String> {
        let wasm = &self.modules[run.module];
        match run.engine.as_str() {
            "node" => node::run(wasm, run.profile.as_deref(), &run.work),
            #[cfg(feature = "wasmtime")]
            "wasmtime" => wasmtime::run(wasm, run),
            other => Err(format!("this build of the tests has no engine {other}")),
        }
    }

    /// Builds a program, and again when it is asked, and says what came of it.
    fn build(&mut self, build: &Build) -> Value {
        // A checked count report names each finding's case.
        hd_driver::copy_report_label(&build.label);
        let reuse = self.reuse.entry(build.label.clone()).or_default();
        let started = Instant::now();
        let run = self.suite.store.run();
        // The build again reads each entry that this one hits, and those that it
        // makes. So it audits them all, and an audit here would be a second one.
        let audit = build.audit && build.again.is_none();
        let out = built(build, &run, reuse, build.threads, audit);
        let seconds = started.elapsed().as_secs_f64();
        if let Some(threads) = build.again {
            let run = self.suite.store.run();
            let again = built(build, &Again(&run), reuse, threads, build.audit);
            alike(&out, &again, [build.threads, threads]);
        }
        let said = described(&out, seconds, out.wasm.as_ref().map(|_| self.modules.len()));
        self.modules.extend(out.wasm.map(Arc::from));
        said
    }
}

fn hex(hash: Hash128) -> String {
    format!("{:032x}", hash.0)
}

/// What a build gave, as the runner reads it (`Built` of
/// `selfhost/src/conformance/suite.hd`).
fn described(out: &Output, seconds: f64, module: Option<usize>) -> Value {
    let diags = &out.diags;
    let diagnostics: Vec<Value> = diags
        .content_order()
        .into_iter()
        .map(|i| {
            json!({
                "code": diags.code[i].as_str(),
                "message": diags.get_text(diags.message[i]),
                "error": diags.severity[i] == Severity::Error,
                "internal": diags.is_internal(i),
                "file": out.files.get(diags.primary[i].file.idx()),
                "lo": diags.primary[i].lo,
            })
        })
        .collect();
    let report = &out.report;
    let body = (report.body_failed > 0).then(|| json!({ "stage": "Body" }));
    let stages = Stage::ALL.into_iter().filter_map(|stage| {
        let tally = report.tally(stage);
        (tally.not_implemented > 0).then(
            || json!({ "stage": stage.name(), "why": tally.first_reason.unwrap_or_default() }),
        )
    });
    let mut reasons = report.reasons.keys().filter(|r| !r.starts_with("Collect"));
    let cases: Vec<TestCase> = out
        .tests
        .iter()
        .map(|test| TestCase {
            file: test.file.clone(),
            kind: test.kind.clone(),
            ignored: test.ignore.is_some(),
            expect_panic: test.expect_panic.clone(),
            unsupported: test.unsupported.clone(),
            run: test.run,
        })
        .collect();
    json!({
        "diagnostics": diagnostics,
        "rendered": if diags.is_empty() { String::new() } else { out.render() },
        "gaps": body.into_iter().chain(stages).collect::<Vec<_>>(),
        "why": report.body_failures.first().or_else(|| reasons.next()).cloned().unwrap_or_default(),
        "module": module.zip(out.wasm.as_deref()).map(|(number, wasm)| {
            json!({ "number": number, "digest": hex(hd_base::hash128(wasm)) })
        }),
        "cases": cases,
        "seconds": seconds,
        "stages": out.counters.stage_ns,
    })
}

/// A wall clock for the times of a build's stages.
struct WallClock(Instant);

impl hd_driver::Clock for WallClock {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

fn sources(files: &Files, mut into: MemorySources) -> MemorySources {
    for (path, text) in files {
        into.insert(path, text);
    }
    into
}

/// One build of `build` on `store`, which makes each cache hit again and
/// compares it when `audit`.
fn built(
    build: &Build,
    store: &dyn CacheStore,
    reuse: &Reuse,
    threads: usize,
    audit: bool,
) -> Output {
    let std = build.package == "std";
    // Cases share one store and usually the same package and entry. The name
    // keeps each program's packs for its own build again.
    let base = if std {
        hd_testkit::std_sources()
    } else {
        MemorySources::named(&build.label)
    };
    let own = sources(&build.files, base);
    let deps: Vec<(&String, MemorySources)> = build
        .deps
        .iter()
        .map(|(name, files)| (name, sources(files, MemorySources::default())))
        .collect();
    let number = |i: usize| u16::try_from(i + 1).expect("packages");
    let wall = WallClock(Instant::now());
    let host = Host {
        clock: if build.timings { &wall } else { &NoClock },
        executor: if threads == 1 {
            Executor::Serial(SerialOrder::Priority)
        } else {
            Executor::Pool(threads)
        },
        ..hd_testkit::serial_host(&own, store)
    };
    let packages = Packages {
        // A shipped library's manifest declares its host traits.
        host_packages: deps
            .iter()
            .enumerate()
            .filter_map(|(i, (name, sources))| {
                let text = hd_project::SourceSet::read(sources, "hd.toml")?;
                let manifest = hd_testkit::manifest(&String::from_utf8_lossy(&text));
                Some(hd_driver::HostPackage {
                    package: number(i),
                    identity: (*name).clone(),
                    versioned_source: None,
                    declarations: manifest.host,
                    manifest: format!("dep.{name}/hd.toml"),
                })
            })
            .collect(),
        requires: deps
            .iter()
            .enumerate()
            .map(|(i, (name, _))| ((*name).clone(), number(i)))
            .collect(),
        deps: deps
            .iter()
            .map(|(name, sources)| Dependency {
                name: (*name).clone(),
                identity: (*name).clone(),
                sources,
                requires: Vec::new(),
                fetched: false,
            })
            .collect(),
        profile: build.profile.clone(),
        target: match build.engine.as_str() {
            "wasmtime" => EngineTarget::Wasmtime,
            _ => EngineTarget::V8,
        },
        wasm_target: WasmTarget::parse(&build.target).expect("the runner names a target"),
        level: level(build.optimized),
        checked: build.checked,
        report: true,
        verify_own: true,
        cache_verification: if audit {
            CacheVerification::Always
        } else {
            CacheVerification::TrustValidated
        },
        verify_tir: build.verify_tir,
        // A file of std is a leaf of it, so the builds share the rest.
        std_leaf: std.then_some(build.primary.as_str()),
        reuse: Some(reuse),
        ..Packages::default()
    };
    let goal = match &build.goal {
        Making::Check => Goal::CheckTests,
        Making::Program { entry } => Goal::Program {
            entry: entry.clone(),
        },
        Making::Tests { module } => Goal::Tests {
            module: Some(module.clone()),
            filter: None,
        },
        Making::Scenario { entry, held } => Goal::Scenario {
            entry: entry.clone(),
            hold: held.as_ref().map(|held| ScenarioHold {
                func: held.name.clone(),
                active: held.active,
            }),
        },
    };
    build_packages(&host, &build.package, &packages, &goal)
}

fn level(optimized: bool) -> OptLevel {
    if optimized {
        OptLevel::Optimized
    } else {
        OptLevel::Dev
    }
}

/// The suite's store for a build made again: it misses the program's linked
/// module, so the build emits and links the program once more, and drops that
/// write, so the first build's entry stays. Every other entry is the warm one
/// that the first build and the suite's other cases wrote.
struct Again<'a>(&'a dyn CacheStore);

impl CacheStore for Again<'_> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        (kind != EntryKind::Link)
            .then(|| self.0.get(kind, key))
            .flatten()
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        (kind != EntryKind::Link)
            .then(|| self.0.get_claimed(kind, key))
            .flatten()
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        if kind != EntryKind::Link {
            self.0.put(kind, key, bytes);
        }
    }
    fn put_many(&self, entries: &[(EntryKind, Hash128, Arc<[u8]>)]) -> bool {
        let mut kept = entries.to_vec();
        kept.retain(|(kind, ..)| *kind != EntryKind::Link);
        self.0.put_many(&kept) && kept.len() == entries.len()
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        self.0.touch(kind, key);
    }
    fn wanted(&self, kind: EntryKind, key: &Hash128) -> bool {
        self.0.wanted(kind, key)
    }
    fn flush_requested(&self) -> bool {
        self.0.flush_requested()
    }
    fn abandon(&self, kind: EntryKind, key: &Hash128) {
        self.0.abandon(kind, key);
    }
    fn claims(&self, kind: EntryKind, key: &Hash128) -> bool {
        kind != EntryKind::Link && self.0.claims(kind, key)
    }
}

/// Panics unless two builds of one program made the same module: emission must
/// not depend on the number of threads, the order in which goals end, or what
/// the store has (#2479, #2485).
fn alike(first: &Output, again: &Output, threads: [usize; 2]) {
    let (a, b) = (first.wasm.as_deref(), again.wasm.as_deref());
    // Without a module only the reports say that the second one's audit failed.
    if a == b && (a.is_some() || first.render() == again.render()) {
        return;
    }
    let detail = match (a, b) {
        (None, None) => format!("they report {}\nand {}", first.render(), again.render()),
        (Some(a), Some(b)) => {
            let at = a.iter().zip(b).position(|(x, y)| x != y);
            let at = at.unwrap_or(a.len().min(b.len()));
            format!(
                "{} and {} bytes, first differing at byte {at}",
                a.len(),
                b.len()
            )
        }
        _ => format!(
            "only {} made a module: {}",
            if a.is_some() {
                "the first"
            } else {
                "the second"
            },
            if a.is_some() { again } else { first }.render()
        ),
    };
    panic!(
        "determinism: the builds on {} threads (cold) and on {} (warm) differ: {detail}",
        threads[0], threads[1]
    );
}

/// The variables that the runner reads.
fn given(threads: usize) -> Value {
    let env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value)))
        .filter(|(name, _)| {
            name.starts_with("HD_CONFORMANCE_")
                || matches!(name.as_str(), "HD_TEST_TIMINGS" | "HD_VERIFY" | "CI")
        })
        .map(|(name, value)| {
            let value = value.into_string();
            let value = value.unwrap_or_else(|_| panic!("{name} must contain valid UTF-8"));
            (name, value)
        })
        .collect();
    json!({ "env": env, "wasmtime": cfg!(feature = "wasmtime"), "jobs": threads })
}

#[derive(Deserialize)]
struct Report {
    notes: Vec<String>,
    text: String,
    failures: Vec<String>,
}

/// Runs `part` of the suite (`Part` of `selfhost/src/conformance/run.hd`).
fn run(part: &Value) {
    let threads = runner::threads(8);
    let given = given(threads);
    let root = root();
    let ask = |suite: &Suite, asked: &Value| {
        let mut job = Job::new(suite);
        runner::job::<Value>(&CONFORMANCE, asked, &mut |request| {
            runner::serve(&root, request, &mut |ask| job.answer(ask))
        })
        .unwrap_or_else(|why| panic!("the conformance runner failed: {why}\n{asked:.300}"))
    };
    let result = |answer: Value| -> Value {
        let answer: Result<Value, String> = serde_json::from_value(answer).expect("a result");
        answer.unwrap_or_else(|why| panic!("conformance harness error: {why}"))
    };
    let suite = Suite {
        store: SingleFlight::new(
            MemoryStore::default(),
            &[
                EntryKind::Check,
                EntryKind::Graph,
                EntryKind::Parse,
                EntryKind::Link,
            ],
        ),
    };
    let plan = json!({ "Plan": { "part": part, "given": given } });
    let plan = result(ask(&suite, &plan));
    // The stack that `hd` gives its command thread, under which the compiler
    // takes a chain of `grammar.limit.chain`'s 10,000 links.
    let stack = hd_sched::pool::WORKER_STACK;
    // The drop of Wasmtime's code cache, after the run, writes its sizes.
    #[cfg(feature = "wasmtime")]
    let (stack, _code) = if plan["wasmtime"] == true {
        (stack.max(wasmtime::worker_stack()), wasmtime::code_cache())
    } else {
        (stack, None)
    };
    let items = plan["items"].as_array().expect("the plan's items");
    let order: Vec<usize> = Deserialize::deserialize(&plan["order"]).expect("the plan's order");
    let started = Instant::now();
    let ran = runner::beside(threads, Some(stack), &order, |i| {
        ask(
            &suite,
            &json!({ "Run": { "item": items[i], "given": given } }),
        )
    });
    let seconds = started.elapsed().as_secs_f64();
    let finish = json!({
        "Finish": { "part": part, "given": given, "plan": plan, "ran": ran, "seconds": seconds }
    });
    let report: Report = serde_json::from_value(result(ask(&suite, &finish))).expect("a report");
    for note in &report.notes {
        println!("{note}");
    }
    // Past the test harness's capture, so a passing run shows it too.
    std::io::stdout()
        .write_all(report.text.as_bytes())
        .expect("print the report");
    assert!(report.failures.is_empty(), "{}", report.failures.join("\n"));
}

#[test]
fn specification_conformance_passes_except_known_failures() {
    run(&json!("Cases"));
}

/// The `tests:` blocks of std's modules, and the tests of its runtime modules
/// (`std_rt/`): `HD_CONFORMANCE_ONLY=std/time.hd` for one.
#[test]
fn std_runtime_modules_pass_their_hd_tests_on_the_linear_backend() {
    run(&json!("StdTests"));
}

/// Each `hd` block of std's documentation: `HD_CONFORMANCE_ONLY=std-doc/time.hd`
/// for one module, or `std-doc/` for all.
#[test]
fn std_documentation_examples_pass_as_doc_tests() {
    run(&json!("StdDocs"));
}

mod examples {
    #[test]
    fn spec_and_doc_examples_check_as_printed() {
        super::run(&serde_json::json!("Examples"));
    }
}

/// A check of the runner itself (`selfhost/src/conformance/probes.hd`).
fn probe(name: &str) {
    run(&json!({ "Probe": { "probe": name } }));
}

#[test]
fn runtime_requires_an_entry_or_registered_tests() {
    probe("Entries");
}

#[test]
fn checked_rooms_reject_leaks_and_double_frees() {
    probe("Audit");
}

#[test]
fn room_body_cache_keeps_checked_and_unchecked_profiles_separate() {
    probe("Profiles");
}

#[test]
fn pending_first_poll_runs_the_entry_again_with_pending_ticks() {
    probe("PendingPoll");
}

#[test]
fn scenarios_that_replace_execution_drive_or_stay_unsupported() {
    probe("Scenarios");
}

#[test]
fn a_lifted_instance_unit_stored_by_one_program_is_emitted_again_alike() {
    probe("LiftedUnits");
}

#[test]
fn a_closure_type_argument_keys_its_unit_by_its_captures_layout() {
    probe("ClosureLayouts");
}

//! The specification conformance suite through the new compiler.
//!
//! Every indexed case must pass, except a case listed in the root
//! `KNOWN_FAILURES.tsv` (`hd_testkit::known_failures`) for the judging
//! engine; a listed case that passes fails the test too, so the list stays
//! exact. Unsupported surface counts as not passing, and crashes always
//! fail. A full run prints the pass, known, fail and unsupported counts and
//! the failure buckets. The CLI tier runs in
//! `hd_command/tests/cli_conformance.rs` under the same rule.
//!
//! `HD_CONFORMANCE_ENGINE=wasmtime` compares runtime programs, including
//! fixture profiles, on both engines and judges by wasmtime.
//! `wasmtime-only` never launches Node for entries or test programs.
//! Each engine runs a build tuned for its own target (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5,
//! Q3): Node runs the `V8` build and wasmtime the `Wasmtime` build, so
//! compare mode builds each runnable program once per target. The
//! default, Node, builds for `V8` only.
//! Test outcomes are compared without their nondeterministic elapsed time.
//! Neither mode falls back to Node after a wasmtime error.
//! Both need the `wasmtime` feature (`cargo test --features wasmtime`).
//! `HD_CONFORMANCE_PIPELINE=optimized` builds every case through the
//! optimized pipeline (`hd_opt::passes::OPTIMIZED`) instead of the dev one, with
//! the checked build profile, under the same rule. `dev` is the default.
//! `HD_CONFORMANCE_WASM_DIGEST=record|check` records the hash of every
//! Wasm module a runtime case runs (its entry under each profile, its test
//! programs and its scenario drive), in
//! `target/conformance-wasm-digests-<target>-<pipeline>.tsv` for each
//! target the engine mode builds, or compares the run with those saved
//! files and fails on any difference. It proves a refactor leaves the
//! emitted code byte-identical; it needs the full runtime suite.
//! `HD_CONFORMANCE_DETERMINISM=1|k/n|warm` builds each runnable goal of a
//! runtime case (of every case, or of the `k`th of `n` shards by path
//! hash) twice on the suite's shared store, once on one thread and once
//! on a pool of eight, the second warm but for its linked module, and
//! fails the case unless both make the same bytes (`warm`: both on one
//! thread). CI's four modes each check one determinism shard, independently
//! of the case partitions within a mode.
//! `HD_CONFORMANCE_SHARD=k/n` selects case indices congruent to k modulo n,
//! after the ordinary target/tier/phase filters. Empty/unset runs all cases.
//! It does not change the per-path determinism selection or executor order.
//! `HD_CONFORMANCE_TIER=lang|std` selects that tier's runtime cases for
//! timing, without applying the rule.
//!
//! `HD_CONFORMANCE_TARGET=wasm32|wasm64` builds every case for that Wasm
//! target (`types.usize.targets`, wasm32 by default) and runs the cases
//! whose `# fixture-target:` allows it.
//!
//! Every case builds with the linear-memory backend, the default
//! (`crates/hd_wasm/DESIGN.md` §23).
//! `HD_CONFORMANCE_CHECKED=1` builds them in checked mode
//! instead (§23.24), under the same rule: a
//! leak, a double free or a count change on a freed block panics
//! `count-audit`, so the case fails.
//! Every case builds through the ownership passes of TIR v2's stage 2,
//! whose decisions the backend emits, and their output is verified
//! (`Packages::verify_own`) even when CI builds the suite in release, so
//! a release-only pass that leaves a body broken, on either pipeline,
//! fails its case as `unsupported:Collect` (#851). Validated std owned-body
//! and emitted-unit cache hits are audited again in the determinism quarter,
//! checked or not; other cases trust their keys and dependencies (#3130,
//! amended 2026-12-22: checked builds no longer audit every hit). The
//! `hd` command audits every hit.

//! `HD_TEST_TIMINGS=1` logs each case's wall time for profiling, with its
//! split: each build's wall time and stage times by task kind, and the
//! time in the Node worker.

use hd_base::SliceSort as _;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use hd_base::Hash128;
use hd_base::Stage;
use hd_cache::{CacheStore, EntryKind, FlightRun, MemoryStore, SingleFlight};
use hd_diag::Severity;
use hd_driver::{
    CacheVerification, Dependency, EngineTarget, Executor, Goal, Host, NoClock, OptLevel, Output,
    Packages, PipelineReport, Reuse, ScenarioHold, WasmTarget, build_packages,
};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use hd_syntax::parse;
use hd_testkit::known_failures::{self, Outcome};

#[path = "../../hd_fmt/examples/conformance/policy.rs"]
mod format_policy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Parse,
    Type,
    Runtime,
}

#[derive(Clone, Debug)]
struct Case {
    path: String,
    phase: Phase,
    expectation: String,
    specification: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail(String),
    Unsupported(String),
    Crash(String),
}

impl Verdict {
    /// The verdict as `KNOWN_FAILURES.tsv` names it; `None` for a pass.
    fn bucket(&self) -> Option<String> {
        match self {
            Verdict::Pass => None,
            Verdict::Fail(code) => Some(format!("fail:{code}")),
            Verdict::Unsupported(stage) => Some(format!("unsupported:{stage}")),
            Verdict::Crash(message) => Some(format!("crash:{message}")),
        }
    }

    /// The verdict of a kept text: `pass`, or [`Verdict::bucket`]'s.
    fn from_text(text: &str) -> Option<Verdict> {
        if text == "pass" {
            return Some(Verdict::Pass);
        }
        let (kind, of) = text.split_once(':')?;
        match kind {
            "fail" => Some(Verdict::Fail(of.to_owned())),
            "unsupported" => Some(Verdict::Unsupported(of.to_owned())),
            "crash" => Some(Verdict::Crash(of.to_owned())),
            _ => None,
        }
    }
}

/// What keeps the verdicts of a run in more than one process, as each case
/// finishes (`hd_command/tests/stage_conformance.rs`), each as the text
/// [`Verdict::from_text`] reads.
pub(crate) trait Record: Sync {
    /// Runs the case at `path`, or gives what an earlier process kept, or
    /// `None` when the run has no time left for it.
    fn judge(&self, path: &str, run: &mut dyn FnMut() -> String) -> Option<String>;

    /// Notes the selected case at `path`, which runs only on another Wasm
    /// target than this run's.
    fn elsewhere(&self, path: &str);
}

#[derive(Default)]
struct Counts {
    pass: usize,
    fail: usize,
    unsupported: usize,
}

struct Fixture {
    sources: MemorySources,
    primary: String,
    text: String,
    tree: bool,
    /// The dependencies of a package-role fixture: each package under
    /// `packages/`, by name (README "Package Roles").
    deps: Vec<(String, MemorySources)>,
    /// Enable allocation/count auditing for its builds.
    checked: bool,
    /// The package its sources are: `fixture`, or `std` for the hd tests
    /// of std's runtime modules ([`STD_RT_TESTS`]).
    package: &'static str,
    /// The unit interfaces its first build decoded, which its later
    /// builds take instead of decoding them again.
    reuse: Reuse,
}

/// The sources with every `.hd` file formatted, and whether any changed.
fn formatted_sources(sources: &MemorySources) -> (MemorySources, bool) {
    let mut formatted = MemorySources::default();
    let mut changed = false;
    for entry in hd_project::SourceSet::list(sources) {
        let bytes = hd_project::SourceSet::read(sources, &entry.path).expect("fixture source");
        let text = String::from_utf8_lossy(&bytes);
        let output = if Path::new(&entry.path)
            .extension()
            .is_some_and(|extension| extension == "hd")
        {
            hd_fmt::format(&text).unwrap_or_else(|_| text.into_owned())
        } else {
            text.into_owned()
        };
        changed |= output.as_bytes() != &bytes[..];
        formatted.insert(&entry.path, &output);
    }
    (formatted, changed)
}

/// The fixture formatted, or `None` when formatting changes none of its
/// sources (its check would repeat the original's exactly).
fn formatted_fixture(fixture: &Fixture) -> Option<Fixture> {
    let (sources, mut changed) = formatted_sources(&fixture.sources);
    let deps: Vec<_> = fixture
        .deps
        .iter()
        .map(|(name, sources)| {
            let (formatted, dep_changed) = formatted_sources(sources);
            changed |= dep_changed;
            (name.clone(), formatted)
        })
        .collect();
    if !changed {
        return None;
    }
    let text = hd_project::SourceSet::read(&sources, &fixture.primary).map_or_else(
        || fixture.text.clone(),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    );
    Some(Fixture {
        sources,
        primary: fixture.primary.clone(),
        text,
        tree: fixture.tree,
        deps,
        checked: fixture.checked,
        package: fixture.package,
        reuse: Reuse::default(),
    })
}

fn diagnostic_signature(output: &Output) -> Vec<(Severity, String)> {
    output
        .diags
        .content_order()
        .into_iter()
        .map(|index| {
            (
                output.diags.severity[index],
                output.diags.code[index].as_str().to_owned(),
            )
        })
        .collect()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn suite_root() -> PathBuf {
    root().join("spec/conformance")
}

fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(suite_root().join("cases.tsv")).expect("cases.tsv");
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 4, "bad cases.tsv row: {line}");
        let phase = match fields[1] {
            "parse" => Phase::Parse,
            "type" => Phase::Type,
            "runtime" => Phase::Runtime,
            other => panic!("unknown conformance phase {other}"),
        };
        out.push(Case {
            path: fields[0].to_owned(),
            phase,
            expectation: fields[2].to_owned(),
            specification: fields[3].to_owned(),
        });
    }
    out
}

/// The default target of every program this harness runs: each engine
/// runs the wasm32 module `hd` builds (spec/conformance/README.md,
/// Fixture Targets).
const HARNESS_TARGET: &str = "wasm32";

/// The Wasm target `HD_CONFORMANCE_TARGET` selects, else wasm32.
fn harness_target() -> WasmTarget {
    let name = selection_env("HD_CONFORMANCE_TARGET");
    let name = name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(HARNESS_TARGET);
    WasmTarget::parse(name).unwrap_or_else(|| panic!("unknown HD_CONFORMANCE_TARGET: {name}"))
}

/// The targets a `# fixture-target:` header may name: the Wasm targets
/// the specification defines (`types.usize.targets`).
const FIXTURE_TARGETS: &[&str] = &["wasm32", "wasm64"];

/// Whether the case of fixture `text` runs on `target`: a fixture without
/// a `# fixture-target:` header runs on every target, one with it only on
/// the target it names. A target the specification does not define is a
/// harness error, never a skip.
fn runs_on(text: &str, target: &str) -> Result<bool, String> {
    match directive(text, "fixture-target") {
        None => Ok(true),
        Some(named) if FIXTURE_TARGETS.contains(&named) => Ok(named == target),
        Some(named) => Err(format!("unknown fixture target `{named}`")),
    }
}

/// The cases of `cases` that run on `target`, in order. The others are
/// skipped: not run and not reported, as a selection leaves a case out.
/// Cost: one read of each case's fixture, before any case builds.
fn on_target(cases: Vec<Case>, target: &str) -> Result<Vec<Case>, String> {
    let mut kept = Vec::with_capacity(cases.len());
    for case in cases {
        let text = std::fs::read_to_string(suite_root().join(&case.path))
            .map_err(|error| format!("{}: {error}", case.path))?;
        if runs_on(&text, target).map_err(|error| format!("{}: {error}", case.path))? {
            kept.push(case);
        }
    }
    Ok(kept)
}

fn directive<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("# {name}: ");
    text.lines().find_map(|line| line.strip_prefix(&prefix))
}

fn load_tree(root: &Path, dir: &Path, sources: &mut MemorySources) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("fixture tree directory")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort_stable();
    for path in paths {
        if path.is_dir() {
            load_tree(root, &path, sources);
        } else if path.extension().is_some_and(|extension| extension == "hd") {
            let relative = path
                .strip_prefix(root)
                .expect("tree root")
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&path).expect("fixture tree file");
            sources.insert(&relative, &text);
        }
    }
}

/// The tier unit of a case: the first unit of its path, `lang` or
/// `std`. Each tier unit keeps its own `trees/` and `packages/`.
fn unit_tier(case: &Case) -> &str {
    case.path.split('/').next().unwrap_or_default()
}

/// The packages of the multi-package environment of `tier`: each
/// directory `TIER/packages/NAME/`, in ascending order of NAME, as a
/// package whose source root holds the directory's files.
fn role_packages(tier: &str) -> Vec<(String, MemorySources)> {
    let dir = suite_root().join(tier).join("packages");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("packages directory")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    names.sort_stable();
    names
        .into_iter()
        .map(|path| {
            // A packaged library is tested from its shipped sources rather
            // than a copied implementation under the fixture directory.
            let package_root = path.join("package-root.txt");
            if package_root.is_file() {
                let relative = std::fs::read_to_string(package_root).expect("package root");
                let package = path.join(relative.trim());
                let manifest =
                    std::fs::read_to_string(package.join("hd.toml")).expect("package manifest");
                let mut sources = MemorySources::default();
                load_tree(&package, &package.join("src"), &mut sources);
                sources.insert("hd.toml", &manifest);
                return (
                    path.file_name()
                        .expect("package name")
                        .to_string_lossy()
                        .into_owned(),
                    sources,
                );
            }
            let mut flat = MemorySources::default();
            load_tree(&path, &path, &mut flat);
            let mut sources = MemorySources::default();
            for entry in hd_project::SourceSet::list(&flat) {
                let text = hd_project::SourceSet::read(&flat, &entry.path).expect("package file");
                sources.insert(
                    &format!("src/{}", entry.path),
                    &String::from_utf8_lossy(&text),
                );
            }
            let name = path
                .file_name()
                .expect("package name")
                .to_string_lossy()
                .into_owned();
            (name, sources)
        })
        .collect()
}

fn fixture(case: &Case) -> Result<Fixture, String> {
    let file = suite_root().join(&case.path);
    let text = std::fs::read_to_string(&file).map_err(|error| error.to_string())?;
    // Cases share one store and usually the same package and entry.
    // Keep each program's packs for its own determinism rebuilds only.
    let mut sources = MemorySources::named(&case.path);
    let mut tree = false;
    let mut deps = Vec::new();
    let mut package = "fixture";
    let primary = if let Some(role) = directive(&text, "fixture-package-role") {
        // The primary file is the root module of a package in the role,
        // which depends on every package under its tier's `packages/`,
        // each a library whose `lib.hd` is its root module.
        if role == "standard-library" {
            sources = hd_testkit::std_sources();
            package = "std";
        } else {
            deps = role_packages(unit_tier(case));
        }
        match role {
            "library" => "src/lib.hd".to_owned(),
            "root-application" => "src/main.hd".to_owned(),
            "standard-library" => format!(
                "conformance/{}.hd",
                file.file_stem().ok_or("Discover")?.to_string_lossy()
            ),
            _ => return Err("Discover".to_owned()),
        }
    } else if let Some(value) = directive(&text, "fixture-package-tree") {
        let Some((name, path)) = value.split_once('/') else {
            return Err("Discover".to_owned());
        };
        let tree_root = suite_root().join(unit_tier(case)).join("trees").join(name);
        load_tree(&tree_root, &tree_root, &mut sources);
        tree = true;
        path.to_owned()
    } else if let Some(layout) = directive(&text, "fixture-test-layout") {
        let stem = file.file_stem().expect("fixture stem").to_string_lossy();
        match layout {
            "test-module" => format!("src/{stem}_test.hd"),
            "integration" => format!("tests/{stem}.hd"),
            _ => return Err("Discover".to_owned()),
        }
    } else {
        "main.hd".to_owned()
    };
    sources.insert(&primary, &text);
    Ok(Fixture {
        sources,
        primary,
        text,
        tree,
        deps,
        checked: checked_runtime(),
        package,
        reuse: Reuse::default(),
    })
}

fn first_unsupported(report: &PipelineReport, back_half: bool) -> Option<String> {
    if report.body_failed > 0 {
        return Some("Body".to_owned());
    }
    // `Goal::CheckTests` checks a package without a program root, so it
    // never collects: the back half is judged by the `Goal::Program` build.
    Stage::ALL
        .into_iter()
        .take_while(|stage| back_half || *stage != Stage::Collect)
        .find_map(|stage| {
            let tally = report.tally(stage);
            // The linear backend's reason names what it does not lower
            // yet, which buckets its known failures.
            let linear = tally
                .first_reason
                .as_deref()
                .and_then(|r| r.strip_suffix(" in the linear backend"));
            (tally.not_implemented > 0).then(|| match linear {
                Some(what) => format!("{}: {what}", stage.name()),
                None => stage.name().to_owned(),
            })
        })
}

/// The suite's store. Its threads start together on a cold std, so their
/// builds share their misses of the kinds a build writes soon after it
/// misses them: one build computes such an entry while the others wait
/// for it. A `depfiles` entry is written when its build ends, so it stays
/// out.
type Store = SingleFlight<MemoryStore>;

fn new_store() -> Store {
    SingleFlight::new(
        MemoryStore::default(),
        &[
            EntryKind::Check,
            EntryKind::Graph,
            EntryKind::Parse,
            EntryKind::Link,
        ],
    )
}

fn build_fixture(fixture: &Fixture, store: &Store, goal: &Goal) -> Output {
    build_sources(fixture, &fixture.sources, store, goal)
}

/// Builds `sources` as the fixture's package, with the fixture's
/// dependencies, for the target of the engine that judges the case.
fn build_sources(fixture: &Fixture, sources: &MemorySources, store: &Store, goal: &Goal) -> Output {
    build_for(fixture, sources, store, goal, engine_mode().judged_target())
}

/// A runnable goal's builds: the judged one, for the judging engine's
/// target, and in compare mode Node's own build for `V8`.
struct Runnable {
    out: Output,
    node: Option<Output>,
}

impl Runnable {
    /// The modules the engines run, once the judged build made one.
    fn modules<'a>(&'a self, judged: &'a [u8]) -> Modules<'a> {
        Modules {
            judged,
            node: match &self.node {
                None => NodeModule::Judged,
                Some(Output {
                    wasm: Some(wasm), ..
                }) => NodeModule::Own(wasm),
                Some(_) => NodeModule::Missing,
            },
        }
    }
}

/// [`build_sources`] for a goal that makes a module to run, built once
/// more for `V8` in compare mode.
fn build_runnable(
    fixture: &Fixture,
    sources: &MemorySources,
    store: &Store,
    goal: &Goal,
) -> Runnable {
    let out = build_sources(fixture, sources, store, goal);
    if let Some([one, two]) = executors() {
        build_again_alike(fixture, sources, store, goal, &out, [one, two]);
    }
    let node = (engine_mode() == EngineMode::Compare)
        .then(|| build_for(fixture, sources, store, goal, EngineTarget::V8));
    Runnable { out, node }
}

/// A program as each engine of the mode runs it: the judged module, and
/// the module Node runs.
#[derive(Clone, Copy)]
struct Modules<'a> {
    judged: &'a [u8],
    node: NodeModule<'a>,
}

/// The module Node runs: the judged one in Node mode; in compare mode the
/// module of its own `V8` build, or none when that build made none.
#[derive(Clone, Copy)]
enum NodeModule<'a> {
    Judged,
    Own(&'a [u8]),
    Missing,
}

impl<'a> Modules<'a> {
    /// The module Node runs.
    fn node(self) -> std::io::Result<&'a [u8]> {
        match self.node {
            NodeModule::Judged => Ok(self.judged),
            NodeModule::Own(wasm) => Ok(wasm),
            NodeModule::Missing => Err(std::io::Error::other(
                "the V8 build made no module where the Wasmtime build did",
            )),
        }
    }
}

/// Whether `HD_TEST_TIMINGS` is set: each case then logs its time split.
fn timings() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("HD_TEST_TIMINGS").is_some())
}

/// A wall clock for a build's stage times, under [`timings`] only.
struct WallClock(Instant);

impl hd_driver::Clock for WallClock {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// One case's time split under [`timings`]: each build's goal, wall time
/// and stage times by task kind, and the time in the Node worker.
#[derive(Default)]
struct Split {
    builds: Vec<(&'static str, Duration, BTreeMap<&'static str, u64>)>,
    node: Duration,
}

thread_local! {
    static SPLIT: RefCell<Split> = RefCell::new(Split::default());
}

/// The case's [`Split`] as one tab-separated line, reset for the next case.
fn take_split() -> String {
    let split = SPLIT.with(|s| std::mem::take(&mut *s.borrow_mut()));
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let mut line = String::new();
    for (goal, wall, stages) in &split.builds {
        let _ = write!(line, "\t{goal} {:.1}", ms(*wall));
        let mut stages: Vec<_> = stages.iter().filter(|(_, ns)| **ns >= 500_000).collect();
        stages.sort_stable_by_key(|(_, ns)| std::cmp::Reverse(**ns));
        for (kind, ns) in stages {
            let _ = write!(line, " [{kind} {:.1}]", ms(Duration::from_nanos(*ns)));
        }
    }
    let _ = write!(line, "\tnode {:.1}", ms(split.node));
    line
}

/// `HD_CONFORMANCE_DETERMINISM`: which runtime cases build each runnable
/// goal again and must make the same module ([`build_again_alike`]).
/// `1` checks every case; `k/n` the cases whose path hash is `k` modulo
/// `n`, so `n` CI jobs share the suite; `warm` every case, both builds
/// on one thread, so a mismatch it still shows is the store's.
#[derive(Clone, Copy)]
struct Determinism {
    shard: u64,
    shards: u64,
    threads: bool,
}

impl Determinism {
    fn contains(self, hash: u64) -> bool {
        hash % self.shards == self.shard
    }
}

fn determinism() -> Option<Determinism> {
    static ON: std::sync::OnceLock<Option<Determinism>> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let value = selection_env("HD_CONFORMANCE_DETERMINISM")?;
        let all = |threads| Determinism {
            shard: 0,
            shards: 1,
            threads,
        };
        match value.as_str() {
            "" => None,
            "1" => Some(all(true)),
            "warm" => Some(all(false)),
            other => {
                let parsed = other
                    .split_once('/')
                    .and_then(|(k, n)| Some((k.parse::<u64>().ok()?, n.parse::<u64>().ok()?)));
                match parsed {
                    Some((shard, shards)) if shard < shards => Some(Determinism {
                        shard,
                        shards,
                        threads: true,
                    }),
                    _ => panic!("HD_CONFORMANCE_DETERMINISM must be 1, warm or k/n with k < n"),
                }
            }
        }
    })
}

thread_local! {
    /// The path hash of the case this worker builds: its
    /// [`Determinism`] shard and the order of its two executors.
    static CASE_HASH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The executors of the case's first build and, when its shard checks
/// determinism, of its build again: one thread and a pool of eight, the
/// pool first for half the cases, so the suite makes each on a cold store
/// and on a warm one.
fn executors() -> Option<[Executor; 2]> {
    let d = determinism()?;
    let hash = CASE_HASH.with(std::cell::Cell::get);
    if !d.contains(hash) {
        return None;
    }
    let one = Executor::Serial(SerialOrder::Priority);
    let eight = if d.threads { Executor::Pool(8) } else { one };
    Some(if (hash / d.shards).is_multiple_of(2) {
        [one, eight]
    } else {
        [eight, one]
    })
}

/// The suite's store for a build made again: it misses the program's
/// linked module, so the build emits and links the program again, and
/// drops that write, so the first build's entry stays. (A program goal
/// stores no package result.) Every other entry is the warm one
/// the first build and the suite's other cases wrote.
struct Again<'a>(&'a dyn CacheStore);

impl Again<'_> {
    fn whole(kind: EntryKind) -> bool {
        matches!(kind, EntryKind::Link)
    }
}

impl CacheStore for Again<'_> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        (!Self::whole(kind))
            .then(|| self.0.get(kind, key))
            .flatten()
    }
    fn get_claimed(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        (!Self::whole(kind))
            .then(|| self.0.get_claimed(kind, key))
            .flatten()
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        if !Self::whole(kind) {
            self.0.put(kind, key, bytes);
        }
    }
    fn put_many(&self, entries: &[(EntryKind, Hash128, Arc<[u8]>)]) {
        let kept: Vec<_> = entries
            .iter()
            .filter(|(kind, _, _)| !Self::whole(*kind))
            .cloned()
            .collect();
        self.0.put_many(&kept);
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
        !Self::whole(kind) && self.0.claims(kind, key)
    }
}

/// Builds `goal` again on the other executor of [`executors`], warm on
/// the suite's store, and panics unless it makes the same module as
/// `first` did. Emission must not depend on the thread count, the order
/// goals finish in, or what the store already holds (#2479, #2485).
/// Cost: the build again skips parsing, checking and stored ownership and
/// units, and emits and links the program once more.
fn build_again_alike(
    fixture: &Fixture,
    sources: &MemorySources,
    store: &Store,
    goal: &Goal,
    first: &Output,
    [one, two]: [Executor; 2],
) {
    let run: FlightRun<'_, MemoryStore> = store.run();
    let again = build_on(
        fixture,
        sources,
        &Again(&run),
        goal,
        engine_mode().judged_target(),
        two,
    );
    let (a, b) = (first.wasm.as_deref(), again.wasm.as_deref());
    if a == b {
        return;
    }
    let name = |e: Executor| match e {
        Executor::Serial(_) => "one thread",
        Executor::Pool(_) => "eight threads",
    };
    let detail = match (a, b) {
        (Some(a), Some(b)) => {
            let at = a
                .iter()
                .zip(b)
                .position(|(x, y)| x != y)
                .unwrap_or(a.len().min(b.len()));
            format!(
                "{} and {} bytes, first differing at byte {at}",
                a.len(),
                b.len()
            )
        }
        (a, b) => format!(
            "a module {} the first time and {} again: {}",
            if a.is_some() { "made" } else { "not made" },
            if b.is_some() { "made" } else { "not made" },
            again.render()
        ),
    };
    panic!(
        "determinism: the build on {} (cold) and again on {} (warm) differ: {detail}",
        name(one),
        name(two)
    );
}

/// [`build_sources`] for `target`.
fn build_for(
    fixture: &Fixture,
    sources: &MemorySources,
    store: &Store,
    goal: &Goal,
    target: EngineTarget,
) -> Output {
    let run: FlightRun<'_, MemoryStore> = store.run();
    let first = executors().map_or(Executor::Serial(SerialOrder::Priority), |e| e[0]);
    build_on(fixture, sources, &run, goal, target, first)
}

/// [`build_for`] on one run of the store, on `executor`.
fn build_on(
    fixture: &Fixture,
    sources: &MemorySources,
    store: &dyn CacheStore,
    goal: &Goal,
    target: EngineTarget,
    executor: Executor,
) -> Output {
    let wall = WallClock(Instant::now());
    let host = Host {
        clock: if timings() { &wall } else { &NoClock },
        executor,
        ..hd_testkit::serial_host(sources, store)
    };
    let packages = Packages {
        host_packages: fixture
            .deps
            .iter()
            .enumerate()
            .filter_map(|(i, (name, sources))| {
                let text = hd_project::SourceSet::read(sources, "hd.toml")?;
                let manifest = hd_project::parse_manifest(&String::from_utf8_lossy(&text))
                    .expect("fixture dependency manifest");
                Some(hd_driver::HostPackage {
                    package: u16::try_from(i + 1).expect("packages"),
                    identity: name.clone(),
                    versioned_source: None,
                    declarations: manifest.host,
                    manifest: format!("dep.{name}/hd.toml"),
                })
            })
            .collect(),
        requires: fixture
            .deps
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (name.clone(), u16::try_from(i + 1).expect("packages")))
            .collect(),
        deps: fixture
            .deps
            .iter()
            .map(|(name, sources)| Dependency {
                name: name.clone(),
                identity: name.clone(),
                sources,
                requires: Vec::new(),
                fetched: false,
            })
            .collect(),
        profile: profile(fixture),
        target,
        wasm_target: harness_target(),
        level: level(),
        checked: fixture.checked,
        report: true,
        verify_own: true,
        cache_verification: if executors().is_some() {
            CacheVerification::Always
        } else {
            CacheVerification::TrustValidated
        },
        verify_tir: selection_env("HD_VERIFY").is_some(),
        // A std fixture's file is a leaf of std, so its builds share the rest.
        std_leaf: (fixture.package == "std").then_some(fixture.primary.as_str()),
        reuse: Some(&fixture.reuse),
        ..Packages::default()
    };
    let out = build_packages(&host, fixture.package, &packages, goal);
    if timings() {
        let name = match goal {
            Goal::Program { .. } => "program",
            Goal::Tests { .. } => "tests",
            Goal::Scenario { .. } => "scenario",
            Goal::CheckTests => "check",
            _ => "other",
        };
        let stages = out.counters.stage_ns.clone();
        SPLIT.with(|s| s.borrow_mut().builds.push((name, wall.0.elapsed(), stages)));
    }
    out
}

/// The host capability traits of the fixture's runtime profile, as the
/// runner passes it to `check` and `test` (README "Runtime Profiles"): the
/// fixture's own traits it names, in the primary module, or the prelude
/// `Console`. `console`, the profile of a fixture that names none, selects
/// no profile.
fn profile(fixture: &Fixture) -> Option<Vec<String>> {
    let module = hd_project::module_path(fixture.package, &fixture.primary);
    hd_testkit::profile_traits(
        directive(&fixture.text, "fixture-runtime-profile")?,
        &module,
    )
}

#[allow(clippy::naive_bytecount)]
fn byte_line(text: &str, byte: u32) -> usize {
    let at = usize::try_from(byte).unwrap_or(text.len()).min(text.len());
    text.as_bytes()[..at]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

fn parse_case(case: &Case, text: &str) -> Verdict {
    let parsed = parse(text.as_bytes());
    match case.expectation.as_str() {
        "accept" if parsed.diagnostics.is_empty() => Verdict::Pass,
        "accept" => Verdict::Fail(parsed.diagnostics[0].code.as_str().to_owned()),
        "reject" => {
            let Some((line, expected)) = hd_testkit::fixture_marker(text, "# diagnostic: ") else {
                return Verdict::Fail("missing-diagnostic-marker".to_owned());
            };
            let errors: Vec<_> = parsed
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .collect();
            if errors.len() == 1
                && errors[0].code.as_str() == expected
                && byte_line(text, errors[0].primary.lo) == line
            {
                Verdict::Pass
            } else {
                Verdict::Fail(errors.first().map_or_else(
                    || "no-diagnostic".to_owned(),
                    |d| d.code.as_str().to_owned(),
                ))
            }
        }
        _ => Verdict::Fail("unsupported-expectation".to_owned()),
    }
}

/// The first error in content order; a warning that sorts before it is
/// not the reason a build failed.
fn first_error(output: &Output) -> usize {
    output
        .diags
        .content_order()
        .into_iter()
        .find(|index| output.diags.severity[*index] == Severity::Error)
        .unwrap_or(0)
}

/// The errors of a check in content order, but for `unsupported`: a stage
/// that declines is progress data, which the report's stage tallies carry
/// (`first_unsupported`), not a diagnostic the fixture is judged on.
fn check_errors(output: &Output) -> Vec<usize> {
    output
        .diags
        .content_order()
        .into_iter()
        .filter(|index| {
            output.diags.severity[*index] == Severity::Error
                && output.diags.code[*index].as_str() != "unsupported"
        })
        .collect()
}

fn diagnostic_verdict(case: &Case, fixture: &Fixture, output: &Output) -> Option<Verdict> {
    let errors = check_errors(output);
    if case.expectation == "accept" {
        return errors
            .first()
            .map(|index| Verdict::Fail(output.diags.code[*index].as_str().to_owned()));
    }
    let Some((line, expected)) = hd_testkit::fixture_marker(&fixture.text, "# diagnostic: ") else {
        return Some(Verdict::Fail("missing-diagnostic-marker".to_owned()));
    };
    let on_marker = |index: usize| {
        let span = output.diags.primary[index];
        fixture.tree
            || (output.files.get(span.file.idx()) == Some(&fixture.primary)
                && byte_line(&fixture.text, span.lo) == line)
    };
    // A rejection needs one error with the marked code and location.
    let code_ok = errors
        .first()
        .is_some_and(|index| output.diags.code[*index].as_str() == expected);
    if errors.len() == 1 && code_ok && errors.first().is_some_and(|index| on_marker(*index)) {
        return Some(Verdict::Pass);
    }
    errors
        .first()
        .map(|index| Verdict::Fail(output.diags.code[*index].as_str().to_owned()))
}

/// `check FILE`, which the runner always gives `--tests`, so it checks
/// the fixture's test code too (README "Command Contract").
///
/// A package-tree fixture also checks the doc tests of its primary file,
/// each as an integration-view module at `tests/$docN.hd`, but for the
/// compile-fail ones, as `hd check --tests` does (README "Package Trees").
fn check_fixture(fixture: &Fixture, store: &Store) -> Output {
    if !fixture.tree {
        return build_fixture(fixture, store, &Goal::CheckTests);
    }
    let mut sources = fixture.sources.clone();
    for (index, doc) in hd_project::doc_tests(&fixture.primary, &fixture.text)
        .into_iter()
        .enumerate()
    {
        if doc.compile_fail.is_none() {
            sources.insert(&format!("tests/$doc{index}.hd"), &doc.program);
        }
    }
    build_sources(fixture, &sources, store, &Goal::CheckTests)
}

fn type_case(case: &Case, fixture: &Fixture, store: &Store) -> Verdict {
    let output = check_fixture(fixture, store);
    if let Some(verdict) = diagnostic_verdict(case, fixture, &output) {
        return verdict;
    }
    if let Some(stage) = first_unsupported(&output.report, false) {
        return Verdict::Unsupported(stage);
    }
    if case.expectation == "accept" {
        return Verdict::Pass;
    }
    Verdict::Fail("no-diagnostic".to_owned())
}

/// The scenario that runs Runtime Execution steps 1 and 2 with its hook
/// instead of replacing them (README "Runtime Scenarios").
const PENDING_FIRST_POLL: &str = "pending-first-poll";

/// Whether the fixture's runtime scenario replaces Runtime Execution steps
/// 1 and 2 with its own procedure: every scenario but `pending-first-poll`
/// (README "Runtime Execution").
fn replacing_scenario(text: &str) -> bool {
    directive(text, "fixture-runtime-scenario").is_some_and(|name| name != PENDING_FIRST_POLL)
}

fn pending_first_poll(text: &str) -> bool {
    directive(text, "fixture-runtime-scenario") == Some(PENDING_FIRST_POLL)
}

fn has_runtime_harness(fixture: &Fixture) -> bool {
    let text = &fixture.text;
    text.lines()
        .any(|line| line.starts_with("tests:") || line.starts_with("## "))
        || directive(text, "fixture-runtime-profile").is_some()
        || replacing_scenario(text)
        || directive(text, "fixture-runtime-pending-function").is_some()
        || directive(text, "fixture-test-layout").is_some()
        || tree_tests_harness(fixture)
}

/// The README's Standard Output: each `# expect-stdout: TEXT` line, or
/// `# expect-stdout:` for an empty one, decoded and followed by a newline.
/// An invalid escape makes the fixture invalid: `Err`.
fn expected_stdout(text: &str) -> Option<Result<String, String>> {
    if directive(text, "expect-empty-stdout") == Some("true") {
        return Some(Ok(String::new()));
    }
    let lines: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            line.strip_prefix("# expect-stdout: ")
                .or_else(|| (line == "# expect-stdout:").then_some(""))
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    let mut out = String::new();
    for line in lines {
        match decode_stdout_line(line) {
            Ok(decoded) => out.push_str(&decoded),
            Err(e) => return Some(Err(e)),
        }
        out.push('\n');
    }
    Some(Ok(out))
}

/// `TEXT` taken literally, except `\\` (a backslash), `\t` (U+0009) and
/// `\u{H}` (the scalar value of 1 to 6 hexadecimal digits).
fn decode_stdout_line(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('u') => {
                if chars.next() != Some('{') {
                    return Err(format!("bad escape in `{text}`"));
                }
                let mut digits = String::new();
                loop {
                    match chars.next() {
                        Some('}') if !digits.is_empty() => break,
                        Some(d) if d.is_ascii_hexdigit() && digits.len() < 6 => digits.push(d),
                        _ => return Err(format!("bad \\u escape in `{text}`")),
                    }
                }
                let scalar = u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| format!("bad \\u scalar in `{text}`"))?;
                out.push(scalar);
            }
            _ => return Err(format!("bad escape in `{text}`")),
        }
    }
    Ok(out)
}

/// A program run's standard output and error, and its status.
struct Ran {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    status: Option<i32>,
}

impl Ran {
    fn success(&self) -> bool {
        self.status == Some(0)
    }
}

// The wasmtime half of the engine modes. Without the feature the modes are
// refused (`EngineMode::from_value`), so `no_wasmtime.rs` never runs.
#[cfg_attr(feature = "wasmtime", path = "conformance/wasmtime.rs")]
#[cfg_attr(not(feature = "wasmtime"), path = "conformance/no_wasmtime.rs")]
mod wasmtime;

// The spec and doc examples, and the package sources, checked in this
// process (`spec_and_doc_examples_check_as_printed`).
#[path = "conformance/examples.rs"]
mod examples;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineMode {
    Node,
    Compare,
    WasmtimeOnly,
}

impl EngineMode {
    fn from_value(value: Option<&str>) -> Self {
        let mode = match value {
            None | Some("" | "node") => Self::Node,
            Some("wasmtime") => Self::Compare,
            Some("wasmtime-only") => Self::WasmtimeOnly,
            Some(other) => panic!("unknown HD_CONFORMANCE_ENGINE: {other}"),
        };
        assert!(
            mode == Self::Node || cfg!(feature = "wasmtime"),
            "HD_CONFORMANCE_ENGINE={} needs the wasmtime engine; rerun with --features wasmtime",
            value.unwrap_or_default()
        );
        mode
    }
}

impl EngineMode {
    /// The engine that judges this mode's runs, as the summaries name it.
    const fn name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Compare | Self::WasmtimeOnly => "wasmtime",
        }
    }

    /// The target of the builds this mode judges: wasmtime judges both
    /// wasmtime modes, so they build for `Wasmtime`; Node builds for `V8`.
    const fn judged_target(self) -> EngineTarget {
        match self {
            Self::Node => EngineTarget::V8,
            Self::Compare | Self::WasmtimeOnly => EngineTarget::Wasmtime,
        }
    }
}

fn engine_mode() -> EngineMode {
    EngineMode::from_value(selection_env("HD_CONFORMANCE_ENGINE").as_deref())
}

fn selection_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => panic!("{name} must contain valid UTF-8"),
    }
}

/// Whether `HD_CONFORMANCE_PIPELINE=optimized` selects the optimized
/// pipeline for every build.
fn optimized_pipeline() -> bool {
    match selection_env("HD_CONFORMANCE_PIPELINE").as_deref() {
        None | Some("" | "dev") => false,
        Some("optimized") => true,
        Some(other) => panic!("unknown HD_CONFORMANCE_PIPELINE: {other}"),
    }
}

/// The selected pipeline's name, for the summary lines.
fn pipeline_name() -> &'static str {
    if optimized_pipeline() {
        "optimized"
    } else {
        "dev"
    }
}

/// Every build's pipeline and runtime, as `KNOWN_FAILURES.tsv` rows name them.
fn build() -> known_failures::Build<'static> {
    known_failures::Build {
        pipeline: Some(pipeline_name()),
        checked: checked_runtime(),
    }
}

/// The optimization level of every build, and of wasmtime's engine.
fn level() -> OptLevel {
    if optimized_pipeline() {
        OptLevel::Optimized
    } else {
        OptLevel::Dev
    }
}

#[test]
fn engine_selection_is_explicit() {
    for value in [None, Some(""), Some("node")] {
        assert_eq!(EngineMode::from_value(value), EngineMode::Node);
    }
    #[cfg(feature = "wasmtime")]
    {
        assert_eq!(
            EngineMode::from_value(Some("wasmtime")),
            EngineMode::Compare
        );
        assert_eq!(
            EngineMode::from_value(Some("wasmtime-only")),
            EngineMode::WasmtimeOnly
        );
    }
}

/// Each engine runs a build tuned for its own target (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5,
/// Q3): the judged build is for the judging engine's target, and compare
/// mode builds once more for `V8`, the module Node runs. Both at the
/// selected level.
#[test]
fn each_engine_runs_a_build_for_its_own_target() {
    assert_eq!(EngineMode::Node.judged_target(), EngineTarget::V8);
    assert_eq!(EngineMode::Compare.judged_target(), EngineTarget::Wasmtime);
    assert_eq!(
        EngineMode::WasmtimeOnly.judged_target(),
        EngineTarget::Wasmtime
    );
    let fixture = unit_fixture(include_str!("programs/conformance/open_main.hd"));
    let built = build_runnable(
        &fixture,
        &fixture.sources,
        &new_store(),
        &Goal::Program {
            entry: "main".to_owned(),
        },
    );
    let mode = engine_mode();
    assert_eq!(
        (built.out.target, built.out.level),
        (mode.judged_target(), level())
    );
    let node = built.node.as_ref().map(|n| (n.target, n.level));
    if mode == EngineMode::Compare {
        assert_eq!(node, Some((EngineTarget::V8, level())));
    } else {
        assert_eq!(node, None);
    }
    let wasm = built.out.wasm.as_deref().expect("the entry links");
    assert!(built.modules(wasm).node().is_ok());
}

#[cfg(not(feature = "wasmtime"))]
#[test]
#[should_panic(expected = "rerun with --features wasmtime")]
fn wasmtime_modes_are_refused_without_the_feature() {
    EngineMode::from_value(Some("wasmtime"));
}

#[test]
#[should_panic(expected = "unknown HD_CONFORMANCE_ENGINE: typo")]
fn unknown_engine_is_not_a_node_fallback() {
    EngineMode::from_value(Some("typo"));
}

/// A runtime case's tier: `std` for a stdlib chapter's case, else `lang`,
/// which also counts a doc example's program (`examples::doc_examples`).
fn tier(case: &Case) -> &'static str {
    if case.specification.starts_with("std/") {
        "std"
    } else {
        "lang"
    }
}

#[derive(Default)]
struct RuntimeStats {
    node_programs: BTreeSet<String>,
    wasmtime_programs: BTreeSet<String>,
    node_harness: BTreeMap<String, usize>,
    wasmtime_harness: BTreeMap<String, usize>,
    test_matches: usize,
    test_comparisons: usize,
    node_elapsed: Duration,
    wasmtime_elapsed: Duration,
    matches: usize,
}

static RUNTIME_STATS: Mutex<BTreeMap<&str, RuntimeStats>> = Mutex::new(BTreeMap::new());
static WASMTIME_DIFFS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Why each runtime case that exited did so: its runtime's message, such
/// as a checked build's count audit, or its first failed test line. The
/// filtered listing prints it in place of the build's first diagnostic.
static EXIT_DETAILS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Records why `case` exited at run time: the first two non-empty lines
/// of `text`, cut to 400 bytes. The first record of a case is kept.
fn note_exit(case: &Case, text: &str) {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut found = lines.by_ref().take(2).collect::<Vec<_>>().join(" | ");
    if found.is_empty() {
        return;
    }
    if found.len() > 400 {
        let mut end = 400;
        while !found.is_char_boundary(end) {
            end -= 1;
        }
        found.truncate(end);
    }
    let mut details = EXIT_DETAILS.lock().expect("exit details lock");
    details.entry(case.path.clone()).or_insert(found);
}

/// The engine differences of compare mode whose case (each difference's
/// first line) no known failure lists.
fn unexpected_differences(diffs: &[String], listed: &BTreeSet<&str>) -> Vec<String> {
    diffs
        .iter()
        .filter(|d| {
            let case = d.lines().next().unwrap_or_default();
            let case = case.split(" test outcomes").next().unwrap_or(case);
            !listed.contains(case)
        })
        .cloned()
        .collect()
}

#[test]
fn engine_differences_fail_the_comparison_unless_listed() {
    let status = "std/fs/a.hd\n  node     Some(3) out \"\" err \"panic\"\n  wasmtime Some(0) out \"ok\" err \"\"".to_owned();
    let output =
        "lang/b.hd\n  node     Some(0) out \"x\" err \"\"\n  wasmtime Some(0) out \"y\" err \"\""
            .to_owned();
    let tests =
        "std/c.hd test outcomes (timing excluded)\n  node     [..]\n  wasmtime [..]".to_owned();
    let diffs = vec![status, output.clone(), tests];
    // A failed Node run, an output mismatch and a test-result mismatch each fail.
    assert_eq!(unexpected_differences(&diffs, &BTreeSet::new()), diffs);
    // A known failure's difference is accounted for there, not here.
    let listed: BTreeSet<&str> = ["std/fs/a.hd", "std/c.hd"].into_iter().collect();
    assert_eq!(unexpected_differences(&diffs, &listed), vec![output]);
    // Equal results record no difference, so they pass.
    assert!(unexpected_differences(&[], &BTreeSet::new()).is_empty());
}

/// Per target, each noted module's digest by case and run.
static WASM_DIGESTS: Mutex<BTreeMap<&str, BTreeMap<String, String>>> = Mutex::new(BTreeMap::new());

/// The name of a target in a digest file's name.
const fn target_name(target: EngineTarget) -> &'static str {
    match target {
        EngineTarget::V8 => "v8",
        EngineTarget::Wasmtime => "wasmtime",
        EngineTarget::Browser => "browser",
    }
}

/// Notes the digest of the module built for `target` that `case` runs as
/// `run`: an entry's runtime profile (`-` for none), `tests`, a doc test
/// `docN`, or `scenario`. For `HD_CONFORMANCE_WASM_DIGEST`.
fn note_wasm_digest(target: EngineTarget, case: &Case, wasm: &[u8], run: &str) {
    if selection_env("HD_CONFORMANCE_WASM_DIGEST").is_none() {
        return;
    }
    let digest = format!("{:032x}", hd_base::hash128(wasm).0);
    let key = format!("{}\t{run}", case.path);
    let mut digests = WASM_DIGESTS.lock().expect("digest lock");
    let digests = digests.entry(target_name(target)).or_default();
    if let Some(old) = digests.insert(key.clone(), digest.clone()) {
        assert_eq!(old, digest, "{key}: one case built two different modules");
    }
}

/// Notes the modules each engine of the mode runs, each under its target.
fn note_modules(case: &Case, wasm: Modules<'_>, run: &str) -> std::io::Result<()> {
    let mode = engine_mode();
    if mode != EngineMode::WasmtimeOnly {
        note_wasm_digest(EngineTarget::V8, case, wasm.node()?, run);
    }
    if mode != EngineMode::Node {
        note_wasm_digest(EngineTarget::Wasmtime, case, wasm.judged, run);
    }
    Ok(())
}

/// Records or checks the digests noted by this run
/// (`HD_CONFORMANCE_WASM_DIGEST=record|check`).
fn finish_wasm_digests() {
    let Some(mode) = selection_env("HD_CONFORMANCE_WASM_DIGEST") else {
        return;
    };
    let pipeline = pipeline_name();
    for (target, digests) in WASM_DIGESTS.lock().expect("digest lock").iter() {
        let file = root().join(format!(
            "target/conformance-wasm-digests-{target}-{pipeline}.tsv"
        ));
        let mut text = String::new();
        for (key, digest) in digests {
            writeln!(text, "{key}\t{digest}").expect("write to a string");
        }
        match mode.as_str() {
            "record" => std::fs::write(&file, text).expect("write the digest file"),
            "check" => {
                let saved = std::fs::read_to_string(&file)
                    .unwrap_or_else(|_| panic!("record {} first", file.display()));
                let old: BTreeSet<&str> = saved.lines().collect();
                let new: BTreeSet<&str> = text.lines().collect();
                let changed: Vec<String> = old
                    .symmetric_difference(&new)
                    .map(|line| (*line).to_owned())
                    .collect();
                assert!(
                    changed.is_empty(),
                    "Wasm digests differ from {}:\n{}",
                    file.display(),
                    changed.join("\n")
                );
            }
            other => panic!("unknown HD_CONFORMANCE_WASM_DIGEST: {other}"),
        }
    }
}

/// Runs only the selected engines. A failed wasmtime setup/run is an
/// error, never an implicit Node fallback.
fn run_program(
    case: &Case,
    wasm: Modules<'_>,
    serial: usize,
    profile: Option<&str>,
) -> std::io::Result<Ran> {
    note_modules(case, wasm, profile.unwrap_or("-"))?;
    let mode = engine_mode();
    let node = if mode == EngineMode::WasmtimeOnly {
        None
    } else {
        let started = Instant::now();
        let ran = run_wasm(wasm.node()?, serial, profile);
        let mut stats = RUNTIME_STATS.lock().expect("runtime stats lock");
        let stats = stats.entry(tier(case)).or_default();
        stats.node_elapsed += started.elapsed();
        stats.node_programs.insert(case.path.clone());
        let ran = ran?;
        Some(ran)
    };
    if mode == EngineMode::Node {
        return Ok(node.expect("Node mode ran Node"));
    }
    wasmtime::run_program(case, wasm.judged, profile, node)
}

/// Execution durations are sums across workers, not elapsed suite wall
/// time. The selected-suite duration includes compilation and all phases.
fn report_runtime(cases: &[Case], results: &[Verdict], elapsed: Duration) {
    let diffs = WASMTIME_DIFFS.lock().expect("diffs lock");
    for d in diffs.iter() {
        println!("wasmtime differs: {d}");
    }
    println!(
        "conformance {:?}, {} pipeline: selected suite wall {:.3}s (including compilation; {} workers), {} output/status differences",
        engine_mode(),
        pipeline_name(),
        elapsed.as_secs_f64(),
        workers(),
        diffs.len()
    );
    if engine_mode() != EngineMode::Node {
        println!("{}", wasmtime::code_cache_line());
    }
    let stats = RUNTIME_STATS.lock().expect("runtime stats lock");
    for name in ["lang", "std"] {
        let selected: Vec<_> = cases
            .iter()
            .zip(results)
            .filter(|(case, _)| case.phase == Phase::Runtime && tier(case) == name)
            .collect();
        if selected.is_empty() {
            continue;
        }
        let mut counts = Counts::default();
        for (_, verdict) in &selected {
            add_count(&mut counts, verdict);
        }
        let empty = RuntimeStats::default();
        let stats = stats.get(name).unwrap_or(&empty);
        println!(
            "{name}: {} runtime cases; pass {} fail {} unsupported {}; {} wasmtime entries, {} Node entries, {} exact entry matches; {} wasmtime test fixtures ({} invocations), {} Node test fixtures ({} invocations); {} / {} test outcome matches (timing excluded); aggregate execution wall Node {:.3}s, wasmtime {:.3}s",
            selected.len(),
            counts.pass,
            counts.fail,
            counts.unsupported,
            stats.wasmtime_programs.len(),
            stats.node_programs.len(),
            stats.matches,
            stats.wasmtime_harness.len(),
            stats.wasmtime_harness.values().sum::<usize>(),
            stats.node_harness.len(),
            stats.node_harness.values().sum::<usize>(),
            stats.test_matches,
            stats.test_comparisons,
            stats.node_elapsed.as_secs_f64(),
            stats.wasmtime_elapsed.as_secs_f64()
        );
    }
}

/// Runs a program's entry on the run host, under the fixture's runtime
/// `profile` when it names one: the run configuration names it, and the
/// host's `profiles.ts` supplies its providers (README "Runtime
/// Profiles").
///
/// Entry runs go through one long-lived Node worker per conformance
/// worker thread (`host/conformance-worker.ts`), started once.
/// Each case gets a fresh host; the worker never reuses one. A case that
/// kills its worker restarts it and reports a plain runtime failure, the
/// same verdict a fresh process's non-zero exit gives. A test program runs
/// in a fresh worker thread of that process (`host/test-run.ts`).
fn run_wasm(wasm: &[u8], serial: usize, profile: Option<&str>) -> std::io::Result<Ran> {
    in_worker(wasm, serial, profile, None)
}

/// Runs one request on this thread's Node worker: an entry run, or with
/// `tests` (`test:init:kind,...`) those cases of a test program, as
/// `host/test.ts` runs them. A request that kills the worker is tried
/// once more on a fresh one.
fn in_worker(
    wasm: &[u8],
    serial: usize,
    profile: Option<&str>,
    tests: Option<&str>,
) -> std::io::Result<Ran> {
    let _timed = Timed(Instant::now());
    in_worker_untimed(wasm, serial, profile, tests)
}

/// Adds the time since it started to the case's Node time when dropped.
struct Timed(Instant);

impl Drop for Timed {
    fn drop(&mut self) {
        if timings() {
            SPLIT.with(|s| s.borrow_mut().node += self.0.elapsed());
        }
    }
}

/// [`in_worker`] without its time split.
fn in_worker_untimed(
    wasm: &[u8],
    serial: usize,
    profile: Option<&str>,
    tests: Option<&str>,
) -> std::io::Result<Ran> {
    ENTRY_WORKER.with(|slot| {
        let mut slot = slot.borrow_mut();
        ensure_worker(&mut slot)?;
        if let Ok(ran) = worker_run(
            slot.as_mut().expect("entry worker"),
            wasm,
            serial,
            profile,
            None,
            tests,
        ) {
            Ok(ran)
        } else {
            *slot = None;
            if ensure_worker(&mut slot).is_err() {
                return Err(std::io::Error::other("node entry worker failed to start"));
            }
            if let Ok(ran) = worker_run(
                slot.as_mut().expect("entry worker"),
                wasm,
                serial,
                profile,
                None,
                tests,
            ) {
                Ok(ran)
            } else {
                *slot = None;
                // The case killed two workers: report what a fresh
                // process crash reports, a runtime failure.
                Ok(Ran {
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    status: Some(1),
                })
            }
        }
    })
}

/// How many cases a worker handles before it is recycled as cheap
/// insurance against V8 heap growth (`f1c55020:future-work/compiler/wasmtime-perf.md`, M38).
const WORKER_USES: usize = 500;

struct EntryWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    uses: usize,
}

impl Drop for EntryWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

thread_local! {
    static ENTRY_WORKER: RefCell<Option<EntryWorker>> = const { RefCell::new(None) };
}

fn worker_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/conformance-worker.ts")
}

fn ensure_worker(slot: &mut Option<EntryWorker>) -> std::io::Result<()> {
    let stale = slot
        .as_mut()
        .is_some_and(|w| w.uses >= WORKER_USES || w.child.try_wait().ok().flatten().is_some());
    if stale {
        *slot = None;
    }
    if slot.is_none() {
        // V8's compile cache keeps the host's compiled modules across
        // worker starts and runs: a start loads in about half the time.
        let mut child = hd_testkit::node::command()
            .env(
                "NODE_COMPILE_CACHE",
                Path::new(env!("CARGO_TARGET_TMPDIR")).join("node-compile-cache"),
            )
            // A property case's engine (`std.testing.engine`).
            .env("HD_TEST_ENGINE", hd_testkit::engine_file())
            .env("HD_TEST_EXECUTABLE", std::env::current_exe()?)
            .arg(worker_script())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("node entry worker has no pipes"));
        };
        *slot = Some(EntryWorker {
            child,
            stdin,
            stdout,
            uses: 0,
        });
    }
    Ok(())
}

fn request_header(
    serial: usize,
    wasm_len: usize,
    profile: Option<&str>,
    scenario: Option<&str>,
    tests: Option<&str>,
) -> Vec<u8> {
    let mut header = String::from("{\"id\":");
    header.push_str(&serial.to_string());
    header.push_str(",\"wasmLen\":");
    header.push_str(&wasm_len.to_string());
    header.push_str(",\"profile\":");
    match profile {
        Some(name) => hd_base::json::push_quoted(&mut header, name),
        None => header.push_str("null"),
    }
    header.push_str(",\"scenario\":");
    match scenario {
        Some(name) => hd_base::json::push_quoted(&mut header, name),
        None => header.push_str("null"),
    }
    if let Some(list) = tests {
        header.push_str(",\"tests\":");
        hd_base::json::push_quoted(&mut header, list);
    }
    header.push_str(",\"args\":[],\"stdinLen\":0}");
    header.into_bytes()
}

/// The number after `"key":` in a response header of numbers only.
fn header_number(header: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let (_, rest) = header.split_once(&needle)?;
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn read_response(worker: &mut EntryWorker) -> std::io::Result<(usize, Ran)> {
    let mut len = [0; 4];
    worker.stdout.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len);
    let len = usize::try_from(len).map_err(std::io::Error::other)?;
    let mut header = vec![0; len];
    worker.stdout.read_exact(&mut header)?;
    let header = String::from_utf8(header).map_err(|e| std::io::Error::other(e.to_string()))?;
    let id = header_number(&header, "id")
        .ok_or_else(|| std::io::Error::other(format!("node entry worker answered {header:?}")))?;
    let status = header_number(&header, "status")
        .ok_or_else(|| std::io::Error::other(format!("node entry worker answered {header:?}")))?;
    let stdout_len = header_number(&header, "stdoutLen")
        .ok_or_else(|| std::io::Error::other(format!("node entry worker answered {header:?}")))?;
    let stderr_len = header_number(&header, "stderrLen")
        .ok_or_else(|| std::io::Error::other(format!("node entry worker answered {header:?}")))?;
    let stdout_len =
        usize::try_from(stdout_len).map_err(|_| std::io::Error::other("negative stdoutLen"))?;
    let stderr_len =
        usize::try_from(stderr_len).map_err(|_| std::io::Error::other("negative stderrLen"))?;
    let mut stdout = vec![0; stdout_len];
    worker.stdout.read_exact(&mut stdout)?;
    let mut stderr = vec![0; stderr_len];
    worker.stdout.read_exact(&mut stderr)?;
    let status = i32::try_from(status).map_err(|_| std::io::Error::other("status out of range"))?;
    let id = usize::try_from(id).map_err(|_| std::io::Error::other("id out of range"))?;
    worker.uses += 1;
    Ok((
        id,
        Ran {
            stdout,
            stderr,
            status: Some(status),
        },
    ))
}

fn worker_run(
    worker: &mut EntryWorker,
    wasm: &[u8],
    serial: usize,
    profile: Option<&str>,
    scenario: Option<&str>,
    tests: Option<&str>,
) -> std::io::Result<Ran> {
    let header = request_header(serial, wasm.len(), profile, scenario, tests);
    let expected = serial;
    worker
        .stdin
        .write_all(&(u32::try_from(header.len()).map_err(std::io::Error::other)?).to_be_bytes())?;
    worker.stdin.write_all(&header)?;
    worker.stdin.write_all(wasm)?;
    worker.stdin.flush()?;
    let (id, ran) = read_response(worker)?;
    // The worker answers in order; a mismatched id means the stream lost
    // sync, so the worker goes.
    if id != expected {
        return Err(std::io::Error::other(
            "node entry worker answered out of order",
        ));
    }
    Ok(ran)
}

/// A fixture whose only harness is its runtime profile: its entry runs
/// under the profile (README "Runtime Profiles"), with no test case, no
/// doc test and no scenario.
fn profile_entry(text: &str) -> bool {
    directive(text, "fixture-runtime-profile").is_some()
        && !text
            .lines()
            .any(|line| line.starts_with("tests:") || line.starts_with("## "))
        && [
            "fixture-runtime-scenario",
            "fixture-runtime-pending-function",
            "fixture-test-layout",
        ]
        .iter()
        .all(|name| directive(text, name).is_none())
}

/// A fixture whose only harness is a single-file `tests:` block, or a
/// single test module or integration test file whose top-level
/// registrations are its test cases.
fn plain_tests(text: &str) -> bool {
    (text.lines().any(|line| line.starts_with("tests:"))
        || directive(text, "fixture-test-layout").is_some())
        && !text.lines().any(|line| line.starts_with("## "))
        && [
            "fixture-runtime-profile",
            "fixture-runtime-scenario",
            "fixture-runtime-pending-function",
            "fixture-package-tree",
        ]
        .iter()
        .all(|name| directive(text, name).is_none())
}

/// Whether a test host result line reports panic category `code`: its
/// `category` field, which the host recorded, never the report text. In
/// the JSON line every quote inside a string is escaped, so the key's
/// unescaped `"category":"` cannot come from program text.
fn reports_panic(line: &str, code: &str) -> bool {
    line.contains(&format!("\"category\":\"{code}\""))
}

/// A package-tree fixture whose only harness is its tree and its primary
/// file: the `tests:` block and the doc comments of the file, or its
/// top-level registrations when it is a test module or an integration test
/// file (README "Package Trees": its test cases are the primary module's,
/// the primary file's doc tests included).
fn tree_tests_harness(fixture: &Fixture) -> bool {
    fixture.tree
        && (fixture
            .text
            .lines()
            .any(|line| line.starts_with("## ") || line.starts_with("tests:"))
            || hd_project::role_of(&fixture.primary) == hd_project::Role::Test)
        && [
            "fixture-runtime-profile",
            "fixture-runtime-scenario",
            "fixture-runtime-pending-function",
        ]
        .iter()
        .all(|name| directive(&fixture.text, name).is_none())
}

/// What the test programs of one case did: the result lines of cases that
/// panicked against their expectation, and whether any other case failed.
#[derive(Default)]
struct TestRun {
    panicked: Vec<String>,
    failed: bool,
}

/// The verdict of a build that reports an error: a failure for an
/// internal error (a compiler bug is never an unsupported construct, so a
/// crash cannot pass as one), unsupported when the first error is
/// `unsupported`, else a failure with its code.
fn build_error(built: &Output) -> Option<Verdict> {
    if !built.diags.has_errors() {
        return None;
    }
    let index = first_error(built);
    if built.diags.is_internal(index) {
        return Some(Verdict::Fail("internal-error".to_owned()));
    }
    if built.diags.code[index].as_str() == "unsupported" {
        return Some(Verdict::Unsupported(
            first_unsupported(&built.report, true).unwrap_or_else(|| "Build".to_owned()),
        ));
    }
    Some(Verdict::Fail(built.diags.code[index].as_str().to_owned()))
}

/// Runs each case of a `Goal::Tests` build in its own instance and adds
/// what they did to `run`; `Err` is the case's verdict when the build
/// cannot run. `program` names the build among the case's test programs
/// (`tests`, or a doc test's `docN`).
fn run_tests(
    case: &Case,
    runnable: &Runnable,
    program: &str,
    serial: usize,
    run: &mut TestRun,
) -> Result<(), Verdict> {
    let built = &runnable.out;
    if let Some(verdict) = build_error(built) {
        return Err(verdict);
    }
    if built.tests.is_empty() {
        return Err(Verdict::Unsupported("TestPlan".to_owned()));
    }
    if built.tests.iter().any(|test| test.unsupported.is_some()) {
        return Err(Verdict::Unsupported("TestCase".to_owned()));
    }
    let runs: Vec<_> = built
        .tests
        .iter()
        .filter(|test| test.ignore.is_none())
        .filter_map(|test| test.run.map(|run| (test, run)))
        .collect();
    // Every case is ignored: nothing runs, so there is no program.
    if runs.is_empty() {
        return Ok(());
    }
    let Some(wasm) = &built.wasm else {
        return Err(Verdict::Unsupported("Link".to_owned()));
    };
    let modules = runnable.modules(wasm);
    note_modules(case, modules, program).map_err(|e| Verdict::Crash(e.to_string()))?;
    let mode = engine_mode();
    let node = if mode == EngineMode::WasmtimeOnly {
        None
    } else {
        let node_wasm = modules.node().map_err(|e| Verdict::Crash(e.to_string()))?;
        let list: Vec<String> = runs
            .iter()
            .map(|(case, (test, init))| format!("{test}:{init}:{}", case.kind))
            .collect();
        let started = Instant::now();
        let result = in_worker(node_wasm, serial, None, Some(&list.join(",")));
        {
            let mut stats = RUNTIME_STATS.lock().expect("runtime stats lock");
            let stats = stats.entry(tier(case)).or_default();
            stats.node_elapsed += started.elapsed();
            *stats.node_harness.entry(case.path.clone()).or_default() += 1;
        }
        let output = result.map_err(|e| Verdict::Crash(e.to_string()))?;
        if !output.success() {
            note_exit(case, &String::from_utf8_lossy(&output.stderr));
        }
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let stdout = if mode == EngineMode::Node {
        node.expect("Node mode ran Node")
    } else {
        wasmtime::test_stdout(case, wasm, &runs, node.as_deref())?
    };
    // One line per case, or per row of an `it_each` case, whose `test`
    // field names its case's export; a table with no rows has one line
    // with `"rows":0` and no outcome.
    let index = |line: &str| -> Option<u32> {
        let rest = line.strip_prefix("{\"test\":")?;
        rest[..rest.find(',')?].parse().ok()
    };
    let mut lines: Vec<(&hd_driver::TestCase, &str)> = Vec::new();
    for line in stdout.lines() {
        let Some(case) = index(line).and_then(|i| runs.iter().find(|(_, (t, _))| *t == i)) else {
            return Err(Verdict::Fail("runtime-exit".to_owned()));
        };
        if !line.contains("\"rows\":0}") {
            lines.push((case.0, line));
        }
    }
    let reported = |t: u32| stdout.lines().any(|line| index(line) == Some(t));
    if runs.iter().any(|(_, (t, _))| !reported(*t)) {
        return Err(Verdict::Fail("runtime-exit".to_owned()));
    }
    for (test, line) in lines {
        if line.contains("\"trapped\":true") {
            match &test.expect_panic {
                Some(code) if reports_panic(line, code) => {}
                _ => {
                    note_exit(case, line);
                    run.panicked.push(line.to_owned());
                }
            }
        } else if !line.contains("\"status\":0,")
            || (test.expect_panic.is_some() && !line.contains(",\"skipped\":"))
        {
            // A runtime skip is ignored even when the registration expects a panic.
            note_exit(case, line);
            run.failed = true;
        }
    }
    Ok(())
}

/// The case's verdict from what its test programs did: a panic needs
/// a case that panicked with `CODE`; any other expectation needs every
/// case to pass.
fn judge_tests(case: &Case, fixture: &Fixture, run: &TestRun) -> Verdict {
    if case.expectation == "panic" {
        let Some((_, code)) = hd_testkit::fixture_marker(&fixture.text, "# panic: ") else {
            return Verdict::Fail("missing-panic-marker".to_owned());
        };
        if run.panicked.iter().any(|line| reports_panic(line, code)) {
            Verdict::Pass
        } else {
            Verdict::Fail("runtime-exit".to_owned())
        }
    } else if run.failed || !run.panicked.is_empty() {
        Verdict::Fail("runtime-exit".to_owned())
    } else {
        Verdict::Pass
    }
}

/// A fixture can share its package with unrelated modules, including
/// the entire standard library. `test FILE` selects only its own module.
fn fixture_test_goal(fixture: &Fixture) -> Goal {
    Goal::Tests {
        module: Some(hd_project::module_path(fixture.package, &fixture.primary)),
        filter: None,
    }
}

/// `test FILE`: each case of the fixture's `tests:` block in its own
/// instance (spec/conformance/README.md, Runtime Execution steps 2 and 3).
fn tests_case(case: &Case, fixture: &Fixture, store: &Store, serial: usize) -> Verdict {
    let built = build_runnable(
        fixture,
        &fixture.sources,
        store,
        &fixture_test_goal(fixture),
    );
    let mut run = TestRun::default();
    match run_tests(case, &built, "tests", serial, &mut run) {
        Ok(()) => judge_tests(case, fixture, &run),
        Err(verdict) => verdict,
    }
}

/// `test FILE` for a package-tree fixture: the primary module's test cases
/// (its `tests:` block, or the registrations of a test module or an
/// integration test file), then each doc test of the primary file as a
/// program of its own, an integration-view module at `tests/$docN.hd`
/// (README "Package Trees"; `module.test.doc.program`). A compile-fail doc
/// test never runs: it passes when its build reports its code
/// (`module.test.doc.compile-fail`).
fn tree_tests_case(case: &Case, fixture: &Fixture, store: &Store, serial: usize) -> Verdict {
    let mut run = TestRun::default();
    if fixture.text.lines().any(|line| line.starts_with("tests:"))
        || hd_project::role_of(&fixture.primary) == hd_project::Role::Test
    {
        let built = build_runnable(
            fixture,
            &fixture.sources,
            store,
            &fixture_test_goal(fixture),
        );
        if let Err(verdict) = run_tests(case, &built, "tests", serial, &mut run) {
            return verdict;
        }
    }
    let docs = hd_project::doc_tests(&fixture.primary, &fixture.text);
    if let Err(verdict) = run_doc_tests(case, fixture, docs, store, serial, &mut run) {
        return verdict;
    }
    judge_tests(case, fixture, &run)
}

/// Builds each of `docs` as an integration-view module at
/// `tests/$docN.hd` beside the fixture's sources, and runs it, or for a
/// compile-fail one checks its code; `Err` is the case's verdict.
fn run_doc_tests(
    case: &Case,
    fixture: &Fixture,
    docs: Vec<hd_project::DocTest>,
    store: &Store,
    serial: usize,
    run: &mut TestRun,
) -> Result<(), Verdict> {
    for (index, doc) in docs.into_iter().enumerate() {
        let path = format!("tests/$doc{index}.hd");
        let mut sources = fixture.sources.clone();
        sources.insert(&path, &doc.program);
        let goal = Goal::Tests {
            module: Some(hd_project::module_path("fixture", &path)),
            filter: None,
        };
        if let Some(code) = &doc.compile_fail {
            let built = build_sources(fixture, &sources, store, &goal);
            if !built.diags.code.iter().any(|found| found.as_str() == code) {
                return Err(build_error(&built)
                    .unwrap_or_else(|| Verdict::Fail("no-diagnostic".to_owned())));
            }
            continue;
        }
        let built = build_runnable(fixture, &sources, store, &goal);
        run_tests(case, &built, &format!("doc{index}"), serial, run)?;
    }
    Ok(())
}

fn runtime_case(case: &Case, fixture: &Fixture, store: &Store, serial: usize) -> Verdict {
    let checked = check_fixture(fixture, store);
    if let Some(index) = check_errors(&checked).first() {
        return Verdict::Fail(checked.diags.code[*index].as_str().to_owned());
    }
    if let Some(stage) = first_unsupported(&checked.report, false) {
        return Verdict::Unsupported(stage);
    }
    // `pending-first-poll` without test cases runs the ordinary entry
    // below, twice; every other replacing scenario drives its own steps.
    let ordinary_pending = pending_first_poll(&fixture.text)
        && !fixture
            .text
            .lines()
            .any(|line| line.starts_with("tests:") || line.starts_with("## "));
    if has_runtime_harness(fixture) && !profile_entry(&fixture.text) && !ordinary_pending {
        let verdict = if tree_tests_harness(fixture) {
            tree_tests_case(case, fixture, store, serial)
        } else if plain_tests(&fixture.text) {
            tests_case(case, fixture, store, serial)
        } else {
            return scenario_case(case, fixture, store, serial);
        };
        if verdict != Verdict::Pass || expected_stdout(&fixture.text).is_none() {
            return verdict;
        }
    }
    let runnable = build_runnable(
        fixture,
        &fixture.sources,
        store,
        &Goal::Program {
            entry: "main".to_owned(),
        },
    );
    let built = &runnable.out;
    if let Some(verdict) = build_error(built) {
        return verdict;
    }
    let Some(wasm) = &built.wasm else {
        return Verdict::Unsupported("Link".to_owned());
    };
    let modules = runnable.modules(wasm);
    let profile = directive(&fixture.text, "fixture-runtime-profile");
    let verdict = entry_verdict(case, fixture, modules, serial, profile);
    if verdict == Verdict::Pass && pending_first_poll(&fixture.text) {
        // README "Runtime Scenarios", `pending-first-poll`: after the
        // ordinary run under `tick`, the entry again with every `tick!`
        // pending on its first poll, which is the `pending-tick` profile;
        // both runs must succeed.
        return entry_verdict(case, fixture, modules, serial, Some("pending-tick"));
    }
    verdict
}

/// Runs the program's entry under `profile` and judges the run by the
/// case's expectation and the fixture's expected standard output.
fn entry_verdict(
    case: &Case,
    fixture: &Fixture,
    wasm: Modules<'_>,
    serial: usize,
    profile: Option<&str>,
) -> Verdict {
    let run = match run_program(case, wasm, serial, profile) {
        Ok(run) => run,
        Err(error) => return Verdict::Crash(error.to_string()),
    };
    judge_run(case, fixture, &run)
}

/// A runtime scenario that replaces the execution steps: builds the
/// entry with `Goal::Scenario` and drives the scenario's own steps on
/// both engines, then judges the drive like an entry run.
fn scenario_case(case: &Case, fixture: &Fixture, store: &Store, serial: usize) -> Verdict {
    let Some(scenario) = directive(&fixture.text, "fixture-runtime-scenario") else {
        return Verdict::Fail("missing-runtime-scenario".to_owned());
    };
    // `pending-first-poll` with test cases runs under the test hosts,
    // which take no runtime profile.
    if scenario == "pending-first-poll" {
        return Verdict::Unsupported("RunCase".to_owned());
    }
    let hold = match scenario {
        // An owned-but-unfinished root is the whole point: holding the
        // root itself keeps it pending with no call running beneath it.
        // `reentrant-poll` leaves that frame active, so the next
        // same-driver poll reports re-entry.
        "competing-drivers" => Some(ScenarioHold {
            func: "main".to_owned(),
            active: false,
        }),
        "reentrant-poll" => Some(ScenarioHold {
            func: "main".to_owned(),
            active: true,
        }),
        _ => {
            directive(&fixture.text, "fixture-runtime-pending-function").map(|name| ScenarioHold {
                func: name.to_owned(),
                active: false,
            })
        }
    };
    let runnable = build_runnable(
        fixture,
        &fixture.sources,
        store,
        &Goal::Scenario {
            entry: "main".to_owned(),
            hold,
        },
    );
    let built = &runnable.out;
    if built.diags.has_errors() {
        let index = first_error(built);
        if built.diags.is_internal(index) {
            return Verdict::Fail("internal-error".to_owned());
        }
        if built.diags.code[index].as_str() == "unsupported" {
            return Verdict::Unsupported(
                first_unsupported(&built.report, true).unwrap_or_else(|| "Build".to_owned()),
            );
        }
        return Verdict::Fail(built.diags.code[index].as_str().to_owned());
    }
    let Some(wasm) = &built.wasm else {
        return Verdict::Unsupported("Link".to_owned());
    };
    let profile = directive(&fixture.text, "fixture-runtime-profile");
    let run = match scenario_run(case, runnable.modules(wasm), serial, profile, scenario) {
        Ok(run) => run,
        Err(error) => return Verdict::Crash(error.to_string()),
    };
    judge_run(case, fixture, &run)
}

/// Drives a scenario's own steps on both engines and compares them, as
/// `run_program` runs and compares an entry.
fn scenario_run(
    case: &Case,
    wasm: Modules<'_>,
    serial: usize,
    profile: Option<&str>,
    scenario: &str,
) -> std::io::Result<Ran> {
    note_modules(case, wasm, "scenario")?;
    let mode = engine_mode();
    let node = if mode == EngineMode::WasmtimeOnly {
        None
    } else {
        let started = Instant::now();
        let node_wasm = wasm.node()?;
        let _timed = Timed(started);
        let ran = ENTRY_WORKER.with(|slot| {
            let mut slot = slot.borrow_mut();
            ensure_worker(&mut slot)?;
            worker_run(
                slot.as_mut().expect("entry worker"),
                node_wasm,
                serial,
                profile,
                Some(scenario),
                None,
            )
        });
        let mut stats = RUNTIME_STATS.lock().expect("runtime stats lock");
        let stats = stats.entry(tier(case)).or_default();
        stats.node_elapsed += started.elapsed();
        stats.node_programs.insert(case.path.clone());
        let ran = ran?;
        Some(ran)
    };
    if mode == EngineMode::Node {
        return Ok(node.expect("Node mode ran Node"));
    }
    wasmtime::drive_scenario(case, wasm.judged, profile, scenario, node)
}

fn judge_run(case: &Case, fixture: &Fixture, run: &Ran) -> Verdict {
    let stdout = String::from_utf8_lossy(&run.stdout);
    let stderr = String::from_utf8_lossy(&run.stderr);
    if !run.success() {
        note_exit(case, &stderr);
    }
    if case.expectation == "panic" {
        let Some((_, expected)) = hd_testkit::fixture_marker(&fixture.text, "# panic: ") else {
            return Verdict::Fail("missing-panic-marker".to_owned());
        };
        if !run.success() && stderr.contains(&format!("panic: {expected}:")) {
            Verdict::Pass
        } else {
            Verdict::Fail("runtime-exit".to_owned())
        }
    } else if !run.success() {
        Verdict::Fail("runtime-exit".to_owned())
    } else if let Some(expected) = expected_stdout(&fixture.text) {
        match expected {
            Ok(expected) if stdout == expected => Verdict::Pass,
            Ok(_) => Verdict::Fail("stdout".to_owned()),
            Err(_) => Verdict::Fail("invalid-expect-stdout".to_owned()),
        }
    } else {
        Verdict::Pass
    }
}

fn run_case(case: &Case, store: &Store, serial: usize) -> Verdict {
    // A checked count report names each finding's case.
    hd_driver::copy_report_label(&case.path);
    let fixture = match fixture(case) {
        Ok(fixture) => fixture,
        Err(stage) => return Verdict::Unsupported(stage),
    };
    match case.phase {
        Phase::Parse => parse_case(case, &fixture.text),
        Phase::Type => type_case(case, &fixture, store),
        Phase::Runtime => runtime_case(case, &fixture, store, serial),
    }
}

/// The backend every case builds with: the linear one, in checked mode
/// when `HD_CONFORMANCE_CHECKED=1`.
fn checked_runtime() -> bool {
    selection_env("HD_CONFORMANCE_CHECKED").is_some_and(|value| value == "1")
}

/// The std package's own hd tests of its private/runtime items: only std
/// may use a runtime module (`module.rt.std-only`), and module-private
/// items must be tested in their declaring module. Each file
/// under `tests/std_rt/` joins std's sources at the path given here: a
/// unit `rt_tests` above the root std unit, since the tests use root
/// modules, which the runtime unit does not reach.
const STD_RT_TESTS: &[(&str, &str)] = &[
    (
        "collections/list.hd",
        include_str!("../../../lib/std/collections/list.hd"),
    ),
    (
        "encoding/inline_keys.hd",
        include_str!("../../../lib/std/encoding/inline_keys.hd"),
    ),
    (
        "encoding/serde.hd",
        include_str!("../../../lib/std/encoding/serde.hd"),
    ),
    ("cmp.hd", include_str!("../../../lib/std/cmp.hd")),
    ("regex.hd", include_str!("../../../lib/std/regex.hd")),
    ("remote.hd", include_str!("../../../lib/std/remote.hd")),
    ("http.hd", include_str!("../../../lib/std/http.hd")),
    ("hash.hd", include_str!("../../../lib/std/hash.hd")),
    (
        "float_text_internal.hd",
        include_str!("../../../lib/std/float_text_internal.hd"),
    ),
    ("testing.hd", include_str!("../../../lib/std/testing.hd")),
    ("time.hd", include_str!("../../../lib/std/time.hd")),
    (
        "testing/engine.hd",
        include_str!("../../../lib/std/testing/engine.hd"),
    ),
    (
        "encoding/hex.hd",
        include_str!("../../../lib/std/encoding/hex.hd"),
    ),
    (
        "encoding/base64.hd",
        include_str!("../../../lib/std/encoding/base64.hd"),
    ),
    (
        "encoding/json.hd",
        include_str!("../../../lib/std/encoding/json.hd"),
    ),
    (
        "rt_tests/memory_tests.hd",
        include_str!("std_rt/memory_tests.hd"),
    ),
    ("rt_tests/ptr_tests.hd", include_str!("std_rt/ptr_tests.hd")),
    (
        "rt_tests/thread_tests.hd",
        include_str!("std_rt/thread_tests.hd"),
    ),
    (
        "rt_tests/alloc_tests.hd",
        include_str!("std_rt/alloc_tests.hd"),
    ),
    (
        "rt_tests/count_tests.hd",
        include_str!("std_rt/count_tests.hd"),
    ),
    (
        "rt_tests/drop_tests.hd",
        include_str!("std_rt/drop_tests.hd"),
    ),
    (
        "rt_tests/dyn_call_tests.hd",
        include_str!("std_rt/dyn_call_tests.hd"),
    ),
    (
        "rt_tests/inline_drop_tests.hd",
        include_str!("std_rt/inline_drop_tests.hd"),
    ),
    (
        "rt_tests/wide_drop_tests.hd",
        include_str!("std_rt/wide_drop_tests.hd"),
    ),
    (
        "rt_tests/list_tests.hd",
        include_str!("std_rt/list_tests.hd"),
    ),
    ("rt_tests/map_tests.hd", include_str!("std_rt/map_tests.hd")),
    (
        "rt_tests/hash_tests.hd",
        include_str!("std_rt/hash_tests.hd"),
    ),
    (
        "rt_tests/compress_tests.hd",
        include_str!("std_rt/compress_tests.hd"),
    ),
    (
        "rt_tests/closure_tests.hd",
        include_str!("std_rt/closure_tests.hd"),
    ),
    ("rt_tests/ref_tests.hd", include_str!("std_rt/ref_tests.hd")),
    (
        "rt_tests/parameter_join_tests.hd",
        include_str!("std_rt/parameter_join_tests.hd"),
    ),
    (
        "rt_tests/loop_exit_tests.hd",
        include_str!("std_rt/loop_exit_tests.hd"),
    ),
    (
        "rt_tests/header_field_tests.hd",
        include_str!("std_rt/header_field_tests.hd"),
    ),
    (
        "rt_tests/task_tests.hd",
        include_str!("std_rt/task_tests.hd"),
    ),
    (
        "rt_tests/checked_tests.hd",
        include_str!("std_rt/checked_tests.hd"),
    ),
    (
        "rt_tests/room_tests.hd",
        include_str!("std_rt/room_tests.hd"),
    ),
    (
        "rt_tests/cycle_tests.hd",
        include_str!("std_rt/cycle_tests.hd"),
    ),
    (
        "rt_tests/scan_tests.hd",
        include_str!("std_rt/scan_tests.hd"),
    ),
    (
        "rt_tests/json_tests.hd",
        include_str!("std_rt/json_tests.hd"),
    ),
];

/// The [`STD_RT_TESTS`] files that require checked ownership coverage or
/// read `std.rt.checked.allocated()`: they also run checked in every mode.
const STD_RT_CHECKED_TOO: &[&str] = &[
    "rt_tests/drop_tests.hd",
    "rt_tests/dyn_call_tests.hd",
    "rt_tests/inline_drop_tests.hd",
    "rt_tests/wide_drop_tests.hd",
    "rt_tests/ref_tests.hd",
    "rt_tests/header_field_tests.hd",
    "rt_tests/parameter_join_tests.hd",
];

/// Every case of each [`STD_RT_TESTS`] file passes on the linear backend,
/// on the engines of the mode, as a `tests` case of the suite would.
#[test]
fn std_runtime_modules_pass_their_hd_tests_on_the_linear_backend() {
    let store = new_store();
    let only = std::env::var("HD_CONFORMANCE_ONLY").ok();
    let parts = only.as_ref().map(|only| {
        only.split(',')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
    });
    if parts.is_none() {
        local_selection_guard(None, STD_RT_TESTS.len());
    }
    let mut selected = 0;
    let runs = STD_RT_TESTS
        .iter()
        .map(|file| {
            (
                file,
                checked_runtime()
                    || matches!(
                        file.0,
                        "rt_tests/room_tests.hd" | "rt_tests/loop_exit_tests.hd"
                    ),
            )
        })
        .chain(
            STD_RT_TESTS
                .iter()
                .filter(|(path, _)| !checked_runtime() && STD_RT_CHECKED_TOO.contains(path))
                .map(|file| (file, true)),
        );
    for (serial, ((path, text), checked)) in runs.enumerate() {
        let case = Case {
            path: format!("std/{path}"),
            phase: Phase::Runtime,
            expectation: "accept".to_owned(),
            specification: if *path == "cmp.hd" {
                "lang/03-names-and-scopes.md#r-names.category.value"
            } else if *path == "regex.hd" {
                "std/regex.md#r-std-regex.time.linear"
            } else if *path == "remote.hd" {
                "lang/10-modules.md#r-module.remote.codec"
            } else if *path == "http.hd" {
                "std/http.md#r-std-http.wire-server.adapter"
            } else if *path == "hash.hd" {
                "std/hash.md#r-std-hash.adler32.value"
            } else if *path == "float_text_internal.hd" {
                "std/num.md#r-std-num.parse.float64-round-trip"
            } else if *path == "time.hd" {
                "std/time.md#r-std-time.timestamp.normalized-parts"
            } else if *path == "testing.hd" {
                "std/testing.md#r-std-testing.choices.node-key"
            } else if *path == "testing/engine.hd" {
                "std/testing.md#r-std-testing.runner.engine.steps"
            } else if *path == "encoding/hex.hd" {
                "std/encoding.md#r-std-encoding.hex.decode"
            } else if *path == "encoding/base64.hd" {
                "std/encoding.md#r-std-encoding.base64.decode"
            } else if *path == "rt_tests/thread_tests.hd" {
                "lang/10-modules.md#thread-intrinsics"
            } else {
                "lang/10-modules.md#memory-intrinsics"
            }
            .to_owned(),
        };
        if parts.as_ref().is_some_and(|parts| {
            !parts
                .iter()
                .any(|part| case.path.contains(part) || case.specification.contains(part))
        }) {
            continue;
        }
        selected += 1;
        let mut sources = hd_testkit::std_sources();
        sources.insert(path, text);
        let fixture = Fixture {
            sources,
            primary: (*path).to_owned(),
            text: (*text).to_owned(),
            tree: false,
            deps: Vec::new(),
            checked,
            package: "std",
            reuse: Reuse::default(),
        };
        let goal = Goal::Tests {
            module: Some(hd_project::module_path("std", path)),
            filter: None,
        };
        let built = build_runnable(&fixture, &fixture.sources, &store, &goal);
        let mut run = TestRun::default();
        let verdict = run_tests(&case, &built, "tests", (1 << 41) + serial, &mut run)
            .map_or_else(|verdict| verdict, |()| judge_tests(&case, &fixture, &run));
        assert_eq!(
            verdict,
            Verdict::Pass,
            "{path}: {:#?}\n{}",
            run.panicked,
            built.out.render()
        );
        println!(
            "std runtime hd tests (linear backend{}) on {}: {path}, {} cases pass",
            if checked { ", checked" } else { "" },
            engine_mode().name(),
            built.out.tests.len()
        );
    }
    assert!(selected > 0, "no std runtime cases matched the selection");
}

/// Every fenced `hd` block of std's documentation runs as a doc test,
/// with std's includes expanded from its manifest (`cli.doc.include.std`).
/// This is the one way std's doc tests run; one module's run is
/// `HD_CONFORMANCE_ONLY=std-doc/time.hd`, or `std-doc/` for all.
#[test]
fn std_documentation_examples_pass_as_doc_tests() {
    use hd_project::SourceSet as _;

    let store = new_store();
    let std = hd_testkit::std_library();
    let only = std::env::var("HD_CONFORMANCE_ONLY").ok();
    let parts = only.as_ref().map(|only| {
        only.split(',')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
    });
    let modules: Vec<_> = std
        .list()
        .into_iter()
        .map(|e| e.path)
        .filter(|path| path != hd_driver::ENTRY_PATH)
        .collect();
    if parts.is_none() {
        local_selection_guard(None, modules.len());
    }
    let mut selected = 0;
    let mut ran = 0;
    for (serial, path) in modules.iter().enumerate() {
        let case = Case {
            path: format!("std-doc/{path}"),
            phase: Phase::Runtime,
            expectation: "accept".to_owned(),
            specification: "cli/command-line.md#r-cli.doc.include.std".to_owned(),
        };
        if parts.as_ref().is_some_and(|parts| {
            !parts
                .iter()
                .any(|part| case.path.contains(part) || case.specification.contains(part))
        }) {
            continue;
        }
        selected += 1;
        // cost: a skim lookup per module; only one with a fence or an
        // include line is lexed and expanded.
        let skim = std.precomputed_skim(path).expect("std skim");
        if !(skim.fences || skim.doc_includes) {
            continue;
        }
        let text = std.text(path).expect("std source");
        let expanded = hd_project::expand_doc_includes(path, &text, |include| {
            let relative = hd_project::doc_include_relative(include, "std")?
                .to_string_lossy()
                .replace('\\', "/");
            let read = std
                .text(&relative)
                .ok_or_else(|| format!("{relative} is no file of the std manifest"))?;
            Ok::<_, String>((Arc::from(relative.as_str()), read))
        })
        .unwrap_or_else(|(at, error)| {
            panic!(
                "{path}:{}: cannot include `{}`: {error}",
                at.line + 1,
                at.path
            )
        });
        // Doc tests are named by the module below `src/` (`cli.test.doc.name`).
        let docs = hd_project::doc_tests(&format!("src/{path}"), &expanded.text);
        if docs.is_empty() {
            continue;
        }
        let names: Vec<_> = docs.iter().map(|d| d.name.clone()).collect();
        let fixture = Fixture {
            sources: MemorySources::default(),
            primary: format!("src/{path}"),
            text: expanded.text,
            tree: true,
            deps: Vec::new(),
            checked: checked_runtime(),
            package: "fixture",
            reuse: Reuse::default(),
        };
        let mut run = TestRun::default();
        let verdict = run_doc_tests(&case, &fixture, docs, &store, (1 << 42) + serial, &mut run)
            .map_or_else(|verdict| verdict, |()| judge_tests(&case, &fixture, &run));
        assert_eq!(
            verdict,
            Verdict::Pass,
            "{path}: {names:?}\n{:#?}",
            run.panicked
        );
        ran += names.len();
        println!(
            "std doc tests on {}: {path}, {} pass",
            engine_mode().name(),
            names.len()
        );
    }
    assert!(selected > 0, "no std module matched the selection");
    println!("std doc tests: {ran} pass");
}

/// A single-file fixture with source `text`, for the runner's own tests.
fn unit_fixture(text: &str) -> Fixture {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", text);
    Fixture {
        sources,
        primary: "main.hd".to_owned(),
        text: text.to_owned(),
        tree: false,
        deps: Vec::new(),
        checked: checked_runtime(),
        package: "fixture",
        reuse: Reuse::default(),
    }
}

/// A runtime case for the runner's own tests.
fn unit_case(expectation: &str, serial: usize) -> Case {
    Case {
        path: format!("runner-unit/{serial}.hd"),
        phase: Phase::Runtime,
        expectation: expectation.to_owned(),
        specification: "lang/11-requirements-and-suspension.md".to_owned(),
    }
}

/// The verdict of the runtime case of `text`. Its serial stays clear of
/// the suite's case indices, so its program files are its own.
fn unit_runtime(text: &str, expectation: &str, serial: usize) -> Verdict {
    let case = unit_case(expectation, serial);
    let store = new_store();
    runtime_case(&case, &unit_fixture(text), &store, (1 << 40) + serial)
}

#[test]
fn runtime_requires_an_entry_or_registered_tests() {
    assert_eq!(
        unit_runtime(
            include_str!("programs/conformance/private_main_panics.hd"),
            "accept",
            90
        ),
        Verdict::Fail("missing-entry-point".to_owned())
    );
    assert_eq!(
        unit_runtime(
            include_str!("programs/conformance/main_pass.hd"),
            "accept",
            91
        ),
        Verdict::Pass
    );
    assert_eq!(
        unit_runtime(
            include_str!("programs/conformance/registered_test.hd"),
            "accept",
            92
        ),
        Verdict::Pass
    );
    assert_eq!(
        unit_runtime(
            include_str!("programs/conformance/main_panics.hd"),
            "accept",
            93
        ),
        Verdict::Fail("runtime-exit".to_owned())
    );
    assert_ne!(
        unit_runtime(
            include_str!("programs/conformance/failing_test.hd"),
            "accept",
            94
        ),
        Verdict::Pass
    );
}

#[test]
fn checked_rooms_reject_leaks_and_double_frees() {
    let probes = [
        // Raw Buffer frees its storage, not values written into it. Losing
        // the inner Buffer must leave one audited room live.
        include_str!("programs/conformance/buffer_lost_with_contents.hd"),
        // Deliberately duplicate raw ownership bits: freeing one alias must
        // poison the room and make the other alias's free fail.
        include_str!("programs/conformance/two_alias_free.hd"),
    ];
    for (i, text) in probes.into_iter().enumerate() {
        let path = "main.hd";
        let mut sources = hd_testkit::std_sources();
        sources.insert(path, text);
        let fixture = Fixture {
            sources,
            primary: path.to_owned(),
            checked: true,
            package: "std",
            ..unit_fixture(text)
        };
        let case = unit_case("panic", 900 + i);
        let runnable = build_runnable(
            &fixture,
            &fixture.sources,
            &new_store(),
            &Goal::Program {
                entry: "main".to_owned(),
            },
        );
        let wasm = runnable.out.wasm.as_ref().expect("room audit program");
        let ran = run_program(&case, runnable.modules(wasm), (1 << 40) + 900 + i, None)
            .expect("room audit run");
        assert_eq!(judge_run(&case, &fixture, &ran), Verdict::Pass);
        let expected = if i == 0 {
            "blocks leaked:"
        } else {
            "double free of the block"
        };
        assert!(
            String::from_utf8_lossy(&ran.stderr).contains(expected),
            "room audit probe {i}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
}

#[test]
fn room_body_cache_keeps_checked_and_unchecked_profiles_separate() {
    let text = include_str!("programs/conformance/room_cache.hd");
    let store = new_store();
    for (i, checked) in [false, true, false, true].into_iter().enumerate() {
        let mut sources = hd_testkit::std_sources();
        let path = "rt_tests/room_cache.hd";
        sources.insert(path, text);
        let fixture = Fixture {
            sources,
            primary: path.to_owned(),
            checked,
            package: "std",
            text: format!("# expect-stdout: {}\n{text}", usize::from(checked)),
            ..unit_fixture(text)
        };
        let runnable = build_runnable(
            &fixture,
            &fixture.sources,
            &store,
            &Goal::Program {
                entry: "rt_tests.room_cache".to_owned(),
            },
        );
        let wasm = runnable.out.wasm.as_ref().unwrap_or_else(|| {
            panic!("room cache build: {}", runnable.out.render());
        });
        let case = unit_case("accept", 910 + i);
        let ran = run_program(&case, runnable.modules(wasm), (1 << 40) + 910 + i, None)
            .expect("room cache run");
        assert_eq!(
            judge_run(&case, &fixture, &ran),
            Verdict::Pass,
            "room cache run {i}, checked={checked}"
        );
    }
}

const PENDING_TICKS: &str = include_str!("programs/conformance/pending_ticks.hd");

#[test]
fn pending_first_poll_runs_the_entry_again_with_pending_ticks() {
    assert_eq!(unit_runtime(PENDING_TICKS, "accept", 0), Verdict::Pass);
    // The scenario run is the entry under `pending-tick`: each tick is
    // pending once, then the calls resume in order, and the run succeeds.
    let fixture = unit_fixture(PENDING_TICKS);
    let built = build_runnable(
        &fixture,
        &fixture.sources,
        &new_store(),
        &Goal::Program {
            entry: "main".to_owned(),
        },
    );
    let wasm = built.out.wasm.as_deref().expect("the entry links");
    let serial = (1 << 40) + 1;
    let ran = run_program(
        &unit_case("accept", 1),
        built.modules(wasm),
        serial,
        Some("pending-tick"),
    )
    .expect("runs");
    assert!(ran.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "first 0\nsecond 1\n");
    // A program whose result differs fails the case.
    let failing = PENDING_TICKS.replace("assert_equal(calls, 2", "assert_equal(calls, 3");
    assert_eq!(
        unit_runtime(&failing, "accept", 2),
        Verdict::Fail("runtime-exit".to_owned())
    );
}

#[test]
fn scenarios_that_replace_execution_drive_or_stay_unsupported() {
    assert!(!replacing_scenario(PENDING_TICKS));
    assert!(!replacing_scenario("pub fn main!() -> void: pass\n"));
    // The cancellation program never pends, so its drive fails the
    // first step; the competing and reentrant drives trap, which the
    // `accept` expectation fails.
    // Each program has its own serial, so its digest row is its own.
    for (serial, name) in [
        (3, "cancellation-cleanup"),
        (6, "competing-drivers"),
        (7, "reentrant-poll"),
    ] {
        let text = format!(
            "# fixture-runtime-scenario: {name}\nfn ready!() -> i32: 42\n\npub fn main!() -> void:\n    _ := ready!()\n\npub fn cleanup_ran() -> bool: true\n"
        );
        assert!(replacing_scenario(&text));
        assert_eq!(
            unit_runtime(&text, "accept", serial),
            Verdict::Fail("runtime-exit".to_owned())
        );
    }
    // The test hosts take no runtime profile, so the scenario's run of
    // test cases cannot hold a tick pending.
    let with_tests = format!("{PENDING_TICKS}\ntests:\n    it(\"runs\"):\n        pass\n");
    assert_eq!(
        unit_runtime(&with_tests, "accept", 4),
        Verdict::Unsupported("RunCase".to_owned())
    );
}

/// A checked dev link stores each unit and, taking it again, emits it
/// again and compares (`hd_wasm::UnitStore::verify`): the unit must be a
/// fixed function of its key. Both cases hold the same `depth`, whose
/// lifted `walk` instance keeps the sibling `down`'s parameter, so the
/// second case takes the first one's units. The checked report names that
/// parameter by its owner's path, not its program-local id, which the two
/// programs number apart (`--all-features`, as CI builds it).
#[test]
fn a_lifted_instance_unit_stored_by_one_program_is_emitted_again_alike() {
    let store = new_store();
    let paths = [
        "lang/functions/closure-types/closures-in-generic-local-functions-beside-a-sibling-have-their-own-types.hd",
        "lang/functions/declarations/generic-local-recursion-through-closure.hd",
    ];
    for (i, path) in paths.into_iter().enumerate() {
        let case = suite_case(path, 960 + i);
        let fixture = Fixture {
            checked: true,
            ..fixture(&case).expect("suite fixture")
        };
        let verdict = runtime_case(&case, &fixture, &store, (1 << 40) + 960 + i);
        assert_eq!(verdict, Verdict::Pass, "{path}");
    }
}

/// A closure type's layout is its owner body's captures, each a value or
/// a shared cell, which the type's canon leaves out. The two cases' `scaled`
/// each pass their one closure to `through`, one sharing a changed local's
/// cell and one copying it, so the second case's `through` instance has the
/// first one's key but not its code: its unit key holds the closure's
/// representation, so it is emitted again, not taken (lane 363's fuzzer).
#[test]
fn a_closure_type_argument_keys_its_unit_by_its_captures_layout() {
    let store = new_store();
    let paths = [
        "lang/functions/closure-types/a-closure-sharing-a-cell-solves-a-type-parameter.hd",
        "lang/functions/closure-types/a-closure-copying-its-capture-solves-a-type-parameter.hd",
    ];
    for (i, path) in paths.into_iter().enumerate() {
        let case = suite_case(path, 970 + i);
        let fixture = Fixture {
            checked: true,
            ..fixture(&case).expect("suite fixture")
        };
        let verdict = runtime_case(&case, &fixture, &store, (1 << 40) + 970 + i);
        assert_eq!(verdict, Verdict::Pass, "{path}");
    }
}

/// A case of the suite's own fixture `path`, for the runner's own tests.
fn suite_case(path: &str, serial: usize) -> Case {
    Case {
        path: path.to_owned(),
        ..unit_case("accept", serial)
    }
}

/// A `# fixture-target: wasm32` case runs on wasm32, the harness's own
/// target, and is skipped on any other; an unmarked case runs on both.
#[test]
fn a_fixture_target_case_runs_only_on_its_target() {
    let marked = suite_case("lang/types/primitive-types/usize-width-wasm32.hd", 0);
    let plain = suite_case("lang/types/primitive-types/usize-len-underflow.hd", 1);
    let paths = |cases: Vec<Case>| cases.into_iter().map(|case| case.path).collect::<Vec<_>>();
    let both = vec![marked.clone(), plain.clone()];
    assert_eq!(
        paths(on_target(both.clone(), HARNESS_TARGET).expect("known targets")),
        [marked.path.clone(), plain.path.clone()]
    );
    assert_eq!(
        paths(on_target(both, "wasm64").expect("known targets")),
        [plain.path]
    );
}

/// A target the specification does not define is an error of the fixture,
/// whatever the harness's target.
#[test]
fn an_unknown_fixture_target_is_a_harness_error() {
    let text = include_str!("programs/conformance/unknown_target.hd");
    for target in [HARNESS_TARGET, "wasm64"] {
        assert_eq!(
            runs_on(text, target),
            Err("unknown fixture target `wasm16`".to_owned())
        );
    }
    assert_eq!(
        runs_on(include_str!("programs/conformance/main_pass.hd"), "wasm64"),
        Ok(true)
    );
    let missing = suite_case("lang/no-such-fixture.hd", 0);
    assert!(
        on_target(vec![missing], HARNESS_TARGET)
            .expect_err("a missing fixture")
            .starts_with("lang/no-such-fixture.hd: ")
    );
}

#[test]
fn a_package_tree_fixture_takes_its_place_in_the_tree() {
    // README "Package Trees": the primary file takes the package path of
    // the header, next to the tree's files, which are not cases.
    let case = suite_case(
        "lang/modules/path-inferred-modules/integration-shared-use.hd",
        5,
    );
    let fixture = fixture(&case).expect("a package-tree fixture");
    assert!(fixture.tree);
    assert!(fixture.deps.is_empty());
    assert_eq!(fixture.primary, "tests/checkout.hd");
    let files: Vec<String> = hd_project::SourceSet::list(&fixture.sources)
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    assert_eq!(
        files,
        ["tests/checkout.hd", "tests/common/mod.hd", "tests/smoke.hd"]
    );
    let primary = hd_project::SourceSet::read(&fixture.sources, "tests/checkout.hd")
        .expect("the primary file");
    assert_eq!(String::from_utf8_lossy(&primary), fixture.text);
    // Its harness is the tree: the primary file is an integration test.
    assert!(tree_tests_harness(&fixture));
    let store = new_store();
    assert_eq!(
        runtime_case(&case, &fixture, &store, (1 << 40) + 5),
        Verdict::Pass
    );
}

#[test]
fn a_package_tree_fixture_that_is_not_test_code_is_no_test_run() {
    // A library file in a tree with no `tests:` block or doc comment has
    // no test cases to run.
    let mut fixture = unit_fixture("pub fn answer() -> i32: 42\n");
    fixture.tree = true;
    fixture.primary = "src/answer.hd".to_owned();
    assert!(!tree_tests_harness(&fixture));
    fixture.primary = "src/answer_test.hd".to_owned();
    assert!(tree_tests_harness(&fixture));
    fixture.primary = "tests/answer.hd".to_owned();
    assert!(tree_tests_harness(&fixture));
}

fn chapter(case: &Case) -> String {
    case.specification
        .split('#')
        .next()
        .unwrap_or(&case.specification)
        .to_owned()
}

fn add_count(counts: &mut Counts, verdict: &Verdict) {
    match verdict {
        Verdict::Pass => counts.pass += 1,
        Verdict::Fail(_) | Verdict::Crash(_) => counts.fail += 1,
        Verdict::Unsupported(_) => counts.unsupported += 1,
    }
}

/// Owner rule (2026-11-21): the full conformance spec runs on CI only. A local
/// run must name the areas a change touches, and may select at most half of the
/// cases: a filter reaching more is the full spec under another name. CI sets
/// `CI=true`.
fn local_selection_guard(selected: Option<usize>, total: usize) {
    if std::env::var("CI").is_ok_and(|ci| ci == "true") {
        return;
    }
    match selected {
        None => panic!(
            "full conformance runs on CI only: set HD_CONFORMANCE_ONLY to the areas your change touches"
        ),
        Some(n) if n * 2 > total => panic!(
            "HD_CONFORMANCE_ONLY selects {n} of {total} cases; more than half is the full spec, which runs on CI only. Name the areas your change touches"
        ),
        Some(_) => {}
    }
}

/// Measured assignments are independent of the existing determinism hash.
/// Cost: parse O(table bytes) once, then O(path bytes) hashing per lookup.
fn measured_shards() -> &'static hd_base::HashMap<&'static str, usize> {
    static TABLE: OnceLock<hd_base::HashMap<&str, usize>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = hd_base::HashMap::default();
        for line in include_str!("data/conformance-shards.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
        {
            let mut fields = line.split('\t');
            let path = fields.next().expect("measured case path");
            let _micros: u64 = fields
                .next()
                .expect("measured duration")
                .parse()
                .expect("integer microseconds");
            let shard = fields
                .next()
                .expect("measured assignment")
                .parse::<usize>()
                .expect("integer shard");
            assert!(
                shard < 2 && fields.next().is_none(),
                "invalid measured shard row"
            );
            assert!(
                table.insert(path, shard).is_none(),
                "duplicate measured path"
            );
        }
        table
    })
}

fn measured_assignment(case: &Case) -> Option<usize> {
    measured_shards().get(case.path.as_str()).copied()
}

/// Partition already-selected cases without changing their manifest order.
/// CI's two shards use measured longest-first assignments; other counts keep
/// ordinal partitioning. The determinism quarter remains independent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CaseShard {
    index: usize,
    count: usize,
}

impl CaseShard {
    fn parse(value: Option<&str>) -> Result<Option<Self>, String> {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        let parsed = value
            .split_once('/')
            .and_then(|(k, n)| Some((k.parse::<usize>().ok()?, n.parse::<usize>().ok()?)));
        match parsed {
            Some((index, count)) if index < count => Ok(Some(Self { index, count })),
            _ => Err("HD_CONFORMANCE_SHARD must be k/n with 0 <= k < n".to_owned()),
        }
    }

    fn contains(self, case: &Case, index: usize) -> bool {
        let assigned = if self.count == 2 {
            measured_assignment(case).unwrap_or_else(|| {
                usize::try_from(hd_base::hash128(case.path.as_bytes()).0 % 2).expect("one bit")
            })
        } else {
            index % self.count
        };
        assigned == self.index
    }

    fn retain(self, cases: &mut Vec<Case>) {
        // cost: O(selected path bytes), one in-place retain pass; the
        // immutable measured table is loaded once, independently of selection.
        let mut index = 0;
        cases.retain(|case| {
            let keep = self.contains(case, index);
            index += 1;
            keep
        });
    }
}

#[test]
fn case_shard_selection_is_explicit_and_validated() {
    for value in [None, Some("")] {
        assert_eq!(CaseShard::parse(value), Ok(None));
    }
    assert_eq!(
        CaseShard::parse(Some("0/1")),
        Ok(Some(CaseShard { index: 0, count: 1 }))
    );
    assert_eq!(
        CaseShard::parse(Some("2/3")),
        Ok(Some(CaseShard { index: 2, count: 3 }))
    );
    for value in [
        "0",
        "0/0",
        "1/1",
        "0/2/3",
        "/2",
        "-1/2",
        "a/2",
        "0/99999999999999999999999999",
    ] {
        assert!(CaseShard::parse(Some(value)).is_err(), "{value}");
    }
}

#[test]
fn case_shards_cover_every_selected_case_once_with_determinism_intact() {
    let all = cases();
    // Metadata only: none of these programs is compiled or executed here.
    for selected in [
        all.clone(),
        all.into_iter()
            .filter(|case| case.phase == Phase::Runtime)
            .collect(),
    ] {
        let expected: Vec<_> = selected.iter().map(|case| case.path.as_str()).collect();
        for count in [1, 2, 3, 7] {
            let mut coverage = BTreeMap::<String, usize>::new();
            let mut deterministic = BTreeMap::<String, usize>::new();
            for index in 0..count {
                let shard = CaseShard { index, count };
                let mut actual = selected.clone();
                shard.retain(&mut actual);
                let paths: Vec<_> = actual.iter().map(|case| case.path.as_str()).collect();
                if count != 2 {
                    assert_eq!(
                        paths,
                        expected
                            .iter()
                            .copied()
                            .skip(index)
                            .step_by(count)
                            .collect::<Vec<_>>()
                    );
                }
                for path in paths {
                    *coverage.entry(path.to_owned()).or_default() += 1;
                }
                // Each existing mode checks hash%4 == mode. Across the case
                // partitions, each runtime path must still be checked once.
                for mode in 0..4 {
                    let determinism = Determinism {
                        shard: mode,
                        shards: 4,
                        threads: true,
                    };
                    for case in &actual {
                        let hash = hd_base::hash128(case.path.as_bytes()).0;
                        let low = u64::try_from(hash & u128::from(u64::MAX)).unwrap();
                        if case.phase == Phase::Runtime && determinism.contains(low) {
                            *deterministic.entry(case.path.clone()).or_default() += 1;
                        }
                    }
                }
            }
            assert_eq!(coverage.len(), expected.len());
            assert!(coverage.values().all(|count| *count == 1));
            assert_eq!(
                deterministic.len(),
                selected
                    .iter()
                    .filter(|case| case.phase == Phase::Runtime)
                    .count()
            );
            assert!(deterministic.values().all(|count| *count == 1));
        }
    }
}

/// Missing paths do not depend on manifest position or the selected subset.
#[test]
fn measured_shards_preserve_order_and_new_case_assignment() {
    let mut new = unit_case("accept", 0);
    new.path = "new-unmeasured-case.hd".to_owned();
    assert!(!measured_shards().contains_key(new.path.as_str()));
    let owner = usize::try_from(hd_base::hash128(new.path.as_bytes()).0 % 2).unwrap();
    let shard = CaseShard {
        index: owner,
        count: 2,
    };
    assert!(shard.contains(&new, 0));
    assert!(shard.contains(&new, 999));
    assert!(
        !CaseShard {
            index: 1 - owner,
            count: 2
        }
        .contains(&new, 0)
    );
    let all = cases();
    let original: hd_base::HashMap<_, _> = all
        .iter()
        .enumerate()
        .map(|(i, case)| (case.path.as_str(), i))
        .collect();
    for index in 0..2 {
        let mut retained = all.clone();
        CaseShard { index, count: 2 }.retain(&mut retained);
        let positions: Vec<_> = retained
            .iter()
            .map(|case| original[case.path.as_str()])
            .collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    }
}

/// `HD_CONFORMANCE_ONLY=a,b`: run only the cases whose path or rule
/// contains one of the comma-separated parts, print each verdict with the
/// first diagnostic or unsupported reason, and judge the selected cases.
fn filtered(cases: Vec<Case>) -> Option<Vec<Case>> {
    let only = std::env::var("HD_CONFORMANCE_ONLY").ok()?;
    let parts: Vec<&str> = only.split(',').filter(|part| !part.is_empty()).collect();
    Some(
        cases
            .into_iter()
            .filter(|case| {
                parts
                    .iter()
                    .any(|part| case.path.contains(part) || case.specification.contains(part))
            })
            .collect(),
    )
}

fn detail(case: &Case, store: &Store) -> String {
    let Ok(fixture) = fixture(case) else {
        return String::new();
    };
    if case.phase == Phase::Parse {
        return String::new();
    }
    let mut output = check_fixture(&fixture, store);
    if case.phase == Phase::Runtime && check_errors(&output).is_empty() {
        let goal = if plain_tests(&fixture.text) || tree_tests_harness(&fixture) {
            fixture_test_goal(&fixture)
        } else {
            Goal::Program {
                entry: "main".to_owned(),
            }
        };
        output = build_fixture(&fixture, store, &goal);
        if let Some(test) = output.tests.iter().find(|test| test.unsupported.is_some()) {
            return format!(
                "test case: {}",
                test.unsupported.clone().unwrap_or_default()
            );
        }
    }
    let mut out = String::new();
    if let Some(line) = output.render().lines().next() {
        out.push_str(line);
    }
    let mut reasons: Vec<_> = output.report.body_failures.iter().take(1).collect();
    if reasons.is_empty() {
        reasons = output
            .report
            .reasons
            .keys()
            .filter(|reason| !reason.starts_with("Collect"))
            .take(1)
            .collect();
    }
    for reason in reasons {
        out.push_str(" | ");
        out.push_str(reason);
    }
    out
}

fn print_filtered(cases: &[Case], results: &[Verdict], store: &Store) {
    let mut chapters: BTreeMap<String, Counts> = BTreeMap::new();
    let mut buckets: BTreeMap<String, usize> = BTreeMap::new();
    for (case, verdict) in cases.iter().zip(results) {
        add_count(chapters.entry(chapter(case)).or_default(), verdict);
        let Some(bucket) = verdict.bucket() else {
            continue;
        };
        *buckets.entry(bucket.clone()).or_default() += 1;
        println!(
            "{bucket}\t{}\t{}\t{}",
            case.path,
            case.expectation,
            match verdict {
                Verdict::Crash(message) => message.clone(),
                Verdict::Fail(code) if code == "runtime-exit" => EXIT_DETAILS
                    .lock()
                    .expect("exit details lock")
                    .get(&case.path)
                    .cloned()
                    .unwrap_or_else(|| detail(case, store)),
                _ => detail(case, store),
            }
        );
    }
    let mut sorted: Vec<_> = buckets.into_iter().collect();
    sorted.sort_stable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (bucket, count) in sorted {
        println!("{count:>5} {bucket}");
    }
    for (name, counts) in &chapters {
        println!(
            "{name}: pass {} fail {} unsupported {}",
            counts.pass, counts.fail, counts.unsupported
        );
    }
}

/// Worker count:
/// `HD_TEST_JOBS` if set to a positive integer, else
/// `min(8, available_parallelism())`. Workers share one [`Store`]: the
/// memory store's maps sit behind a `Mutex` (`CacheStore` is `Sync`), and
/// a missing entry of a single-flight kind is built by one worker while
/// the others wait for it.
fn workers() -> usize {
    if let Ok(value) = std::env::var("HD_TEST_JOBS")
        && let Ok(n) = value.trim().parse::<usize>()
        && n >= 1
    {
        return n;
    }
    std::thread::available_parallelism().map_or(8, |n| n.get().min(8))
}

/// Runs every case on a pool of worker threads. Results stay in case
/// order, so the verdicts match the sequential run. `serial` is
/// the case index, so each runtime case still gets unique
/// `conformance-{serial}.wasm` and `.json` names under
/// `CARGO_TARGET_TMPDIR` and workers never share a file.
///
/// Workers take the costliest cases first, so no slow case starts last
/// and holds the run open: runtime cases, which build and run a module,
/// before the parse and type cases, and within each the largest fixture
/// file first. A runtime case costs about 30 times a type case on
/// average, and the widest fixtures take many seconds to compile.
///
/// A case that `record` has no time for has no verdict.
fn run_all(
    cases: &[Case],
    store: &Store,
    record: Option<&dyn Record>,
) -> (Vec<Option<Verdict>>, Vec<Duration>) {
    let timings = timings();
    let size =
        |case: &Case| std::fs::metadata(suite_root().join(&case.path)).map_or(0, |m| m.len());
    let mut order: Vec<usize> = (0..cases.len()).collect();
    order.sort_stable_by_cached_key(|&i| {
        let case = &cases[i];
        (case.phase != Phase::Runtime, std::cmp::Reverse(size(case)))
    });
    let judged = |serial: usize| {
        let started = Instant::now();
        let case = &cases[serial];
        if timings {
            eprintln!("conformance-case-start\t{}", case.path);
        }
        // The thread's Node worker starts while the case builds, so the
        // first run on each thread does not wait for Node to load.
        if case.phase == Phase::Runtime && engine_mode() != EngineMode::WasmtimeOnly {
            ENTRY_WORKER.with(|slot| {
                let _ = ensure_worker(&mut slot.borrow_mut());
            });
        }
        let hash = hd_base::hash128(case.path.as_bytes()).0;
        let low = u64::try_from(hash & u128::from(u64::MAX)).expect("the low half");
        CASE_HASH.with(|h| h.set(low));
        let verdict = caught(|| run_case(case, store, serial));
        let elapsed = started.elapsed();
        if timings {
            eprintln!(
                "conformance-case\t{}\t{:.6}{}",
                case.path,
                elapsed.as_secs_f64(),
                take_split()
            );
        }
        (verdict, elapsed)
    };
    pool(cases.len(), &order, |serial| {
        let Some(record) = record else {
            let (verdict, elapsed) = judged(serial);
            return (Some(verdict), elapsed);
        };
        let mut spent = Duration::ZERO;
        let text = record.judge(&cases[serial].path, &mut || {
            let (verdict, elapsed) = judged(serial);
            spent = elapsed;
            verdict.bucket().unwrap_or_else(|| "pass".to_owned())
        });
        let verdict = text.map(|text| {
            Verdict::from_text(&text)
                .unwrap_or_else(|| panic!("a kept verdict does not read: {text}"))
        });
        (verdict, spent)
    })
    .into_iter()
    .unzip()
}

/// At most ten entries per phase: one bounded insertion per case, O(n)
/// work and thirty indices of storage. Equal times retain case order.
fn slowest_cases(cases: &[Case], elapsed: &[Duration]) -> [(Phase, Vec<usize>); 3] {
    assert_eq!(cases.len(), elapsed.len());
    let mut phases = [
        (Phase::Parse, Vec::with_capacity(10)),
        (Phase::Type, Vec::with_capacity(10)),
        (Phase::Runtime, Vec::with_capacity(10)),
    ];
    for (index, case) in cases.iter().enumerate() {
        let phase = match case.phase {
            Phase::Parse => 0,
            Phase::Type => 1,
            Phase::Runtime => 2,
        };
        let top: &mut Vec<usize> = &mut phases[phase].1;
        let at = top.partition_point(|&other| elapsed[other] >= elapsed[index]);
        if at < 10 {
            if top.len() == 10 {
                top.pop();
            }
            top.insert(at, index);
        }
    }
    phases
}

#[test]
fn slowest_cases_keeps_ten_per_phase_and_stable_ties() {
    let cases: Vec<_> = (0..36)
        .map(|i| Case {
            path: format!("case-{i}"),
            phase: [Phase::Parse, Phase::Type, Phase::Runtime][i % 3],
            expectation: String::new(),
            specification: String::new(),
        })
        .collect();
    let elapsed: Vec<_> = (0..36).map(|i| Duration::from_secs(i / 3)).collect();
    for (phase, (_, top)) in slowest_cases(&cases, &elapsed).iter().enumerate() {
        assert_eq!(
            *top,
            (2..12)
                .rev()
                .map(|rank| rank * 3 + phase)
                .collect::<Vec<_>>()
        );
    }
    for (phase, (_, top)) in slowest_cases(&cases, &[Duration::ZERO; 36])
        .iter()
        .enumerate()
    {
        assert_eq!(
            *top,
            (0..10).map(|rank| rank * 3 + phase).collect::<Vec<_>>()
        );
    }
}

/// Print before verdict assertions, past the test harness's capture, so
/// failing shards and successful shards both retain their timing report.
fn report_slowest(cases: &[Case], elapsed: &[Duration]) {
    let mut report = String::new();
    for (phase, indices) in slowest_cases(cases, elapsed) {
        let name = match phase {
            Phase::Parse => "parse",
            Phase::Type => "type",
            Phase::Runtime => "runtime",
        };
        let _ = writeln!(report, "conformance slowest {name} cases (wall seconds):");
        for index in indices {
            let _ = writeln!(
                report,
                "  {:.6}\t{}",
                elapsed[index].as_secs_f64(),
                cases[index].path
            );
        }
    }
    std::io::stdout()
        .write_all(report.as_bytes())
        .expect("print slowest conformance cases");
}

/// `run`'s verdict, or a crash with the message of its panic.
fn caught(run: impl FnOnce() -> Verdict) -> Verdict {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_owned());
        Verdict::Crash(message)
    })
}

/// `run(i)` for every `i` below `len`, on [`workers`] threads that take
/// the indices in `order`; the results are by index. A worker gets the
/// stack `hd` gives its command thread (`hd_sched::pool::WORKER_STACK`),
/// under which the compiler takes a chain of `grammar.limit.chain`'s
/// 10,000 links, or the larger stack a wasmtime engine needs when one
/// runs. Untouched stack pages cost address space only.
fn pool<R: Send>(len: usize, order: &[usize], run: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let count = workers().min(len.max(1));
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = (0..len).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..count {
            let stack = if engine_mode() == EngineMode::Node {
                hd_sched::pool::WORKER_STACK
            } else {
                wasmtime::worker_stack().max(hd_sched::pool::WORKER_STACK)
            };
            let builder = std::thread::Builder::new().stack_size(stack);
            builder
                .spawn_scoped(scope, || {
                    while let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let result = run(index);
                        *slots[index].lock().expect("results lock") = Some(result);
                    }
                })
                .expect("spawn conformance worker");
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().expect("results lock").expect("result"))
        .collect()
}

#[test]
fn specification_conformance_passes_except_known_failures() {
    judge_the_suite(None);
}

/// The selected cases, judged: the test above, and with a ported stage in
/// place of a Rust one `hd_command/tests/stage_conformance.rs`, which gives
/// a `record`. It judges the cases that have a verdict, then fails when any
/// has none.
pub(crate) fn judge_the_suite(record: Option<&dyn Record>) {
    let mode = engine_mode();
    let all = cases();
    let only = filtered(all.clone());
    local_selection_guard(only.as_ref().map(Vec::len), all.len());
    let named = only.clone().unwrap_or(all);
    let mut cases = on_target(named.clone(), harness_target().name())
        .unwrap_or_else(|error| panic!("conformance harness error: {error}"));
    if let Some(record) = record {
        let here: BTreeSet<&str> = cases.iter().map(|case| case.path.as_str()).collect();
        for case in named.iter().filter(|c| !here.contains(c.path.as_str())) {
            record.elsewhere(&case.path);
        }
    }
    let selected_tier = selection_env("HD_CONFORMANCE_TIER");
    if let Some(name) = &selected_tier {
        assert!(
            matches!(name.as_str(), "lang" | "std"),
            "HD_CONFORMANCE_TIER must be lang or std"
        );
        cases.retain(|case| case.phase == Phase::Runtime && tier(case) == name);
    }
    // `HD_CONFORMANCE_PHASE=runtime` (CI): only the cases that run. A parse
    // or type case only checks, so its verdict is the same in every engine,
    // pipeline and checked mode; CI runs those in one mode only.
    let runtime_only = selection_env("HD_CONFORMANCE_PHASE")
        .filter(|phase| !phase.is_empty())
        .is_some_and(|phase| {
            assert_eq!(phase, "runtime", "HD_CONFORMANCE_PHASE must be runtime");
            true
        });
    if runtime_only {
        cases.retain(|case| case.phase == Phase::Runtime);
    }
    let shard = CaseShard::parse(selection_env("HD_CONFORMANCE_SHARD").as_deref())
        .unwrap_or_else(|error| panic!("{error}"));
    if let Some(shard) = shard {
        let total = cases.len();
        shard.retain(&mut cases);
        println!(
            "conformance case shard {}/{}: {} of {total} selected cases",
            shard.index,
            shard.count,
            cases.len()
        );
    }
    let store = new_store();
    let started = Instant::now();
    let (results, case_elapsed) = {
        // Installed for the run; its drop publishes the cache's sizes.
        let _code = (mode != EngineMode::Node)
            .then(wasmtime::code_cache)
            .flatten();
        run_all(&cases, &store, record)
    };
    let mut unjudged = Vec::new();
    let ((cases, results), case_elapsed): ((Vec<Case>, Vec<Verdict>), Vec<Duration>) = cases
        .into_iter()
        .zip(results)
        .zip(case_elapsed)
        .filter_map(|((case, verdict), elapsed)| {
            let Some(verdict) = verdict else {
                unjudged.push(case.path);
                return None;
            };
            Some(((case, verdict), elapsed))
        })
        .unzip();
    let elapsed = started.elapsed();
    report_slowest(&cases, &case_elapsed);
    finish_wasm_digests();
    if mode != EngineMode::Node || selected_tier.is_some() {
        report_runtime(&cases, &results, elapsed);
    }
    let known = known_failures::load(&root());
    let pinned: BTreeSet<_> = known
        .iter()
        .filter(|row| {
            row.engine
                .as_deref()
                .is_some_and(|selector| selector.contains('@'))
                && row.applies_in(mode.name(), build())
        })
        .map(|row| row.path.as_str())
        .collect();
    // A case whose engines disagree fails the comparison (#2610), unless a
    // known failure lists it: a run judged by Wasmtime alone must not pass
    // a Node failure.
    let listed: BTreeSet<&str> = known.iter().map(|row| row.path.as_str()).collect();
    let differing = unexpected_differences(&WASMTIME_DIFFS.lock().expect("diffs lock"), &listed);
    assert!(
        differing.is_empty(),
        "the engines differ on cases no known failure lists:\n{}",
        differing.join("\n")
    );
    let crashes: Vec<_> = cases
        .iter()
        .zip(&results)
        .filter(|(case, verdict)| {
            matches!(verdict, Verdict::Crash(_)) && !pinned.contains(case.path.as_str())
        })
        .map(|(case, verdict)| format!("{}: {verdict:?}", case.path))
        .collect();
    assert!(
        crashes.is_empty(),
        "compiler crashes:\n{}",
        crashes.join("\n")
    );

    if only.is_some() || selected_tier.is_some() {
        print_filtered(&cases, &results, &store);
    }
    let engine = mode.name();
    let outcomes: Vec<Outcome<'_>> = cases
        .iter()
        .zip(&results)
        .map(|(case, verdict)| Outcome {
            path: &case.path,
            bucket: verdict.bucket(),
        })
        .collect();
    let (summary, errors) =
        if only.is_some() || selected_tier.is_some() || runtime_only || shard.is_some() {
            known_failures::judge_selection("driver", engine, build(), &known, &outcomes)
        } else {
            known_failures::judge(
                "driver",
                engine,
                build(),
                &known,
                |path| !path.starts_with("cli/"),
                &outcomes,
            )
        };
    // Straight to stdout, past the test harness's capture, so a passing run
    // shows the counts too.
    std::io::stdout()
        .write_all(summary.as_bytes())
        .expect("print the summary");
    assert!(
        errors.is_empty(),
        "conformance cases break the KNOWN_FAILURES.tsv rule:\n{}",
        errors.join("\n")
    );
    assert!(
        unjudged.is_empty(),
        "{} cases have no verdict yet",
        unjudged.len()
    );
}

#[test]
fn formatter_preserves_every_parseable_conformance_check_verdict_and_code() {
    let store = new_store();
    let exemptions = format_policy::exemptions(&suite_root()).expect("format-exempt.tsv");
    let cases = if std::env::var_os("HD_CONFORMANCE_ONLY").is_some() {
        filtered(cases()).expect("HD_CONFORMANCE_ONLY is set")
    } else {
        cases()
    };
    for case in cases {
        if format_policy::protected(&case.specification, &case.path, &exemptions) {
            continue;
        }
        let fixture = fixture(&case)
            .unwrap_or_else(|reason| panic!("{} could not be loaded: {reason}", case.path));
        if !parse(fixture.text.as_bytes()).is_ok() {
            continue;
        }
        // Most fixtures are already formatted: formatting them changes no
        // byte, so both checks would be the same work (about 2 min on CI).
        let Some(formatted) = formatted_fixture(&fixture) else {
            continue;
        };
        let before = check_fixture(&fixture, &store);
        let after = check_fixture(&formatted, &store);
        assert_eq!(
            diagnostic_signature(&after),
            diagnostic_signature(&before),
            "{} changed its check verdict or diagnostic codes after formatting",
            case.path
        );
    }
}

/// Every type-phase reject case, checked: none reaches an internal error
/// (`hd_diag::DiagBuf::internal_error`), such as a body that fails the TIR
/// verifier. Error recovery must leave a body the verifier accepts, so a
/// rejected program reports its diagnostic and never a compiler bug. The
/// suite's judging leaves stopped stages out of a case's errors, so a case
/// can pass with an internal error beside its diagnostic; this test does
/// not let it.
#[test]
fn no_typing_invalid_fixture_reaches_an_internal_error() {
    let cases = cases();
    let cases = if std::env::var_os("HD_CONFORMANCE_ONLY").is_some() {
        filtered(cases).expect("named conformance selection")
    } else {
        cases
    };
    let cases: Vec<Case> = cases
        .into_iter()
        .filter(|case| case.phase == Phase::Type && case.expectation == "reject")
        .collect();
    assert!(!cases.is_empty(), "no type-phase reject cases");
    let store = new_store();
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers().min(cases.len()) {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let fixture = fixture(case).expect("fixture");
                    let output = check_fixture(&fixture, &store);
                    for index in 0..output.diags.len() {
                        if output.diags.is_internal(index) {
                            let message = output.diags.get_text(output.diags.message[index]);
                            let line = format!("{}: {message}", case.path);
                            found.lock().expect("found lock").push(line);
                        }
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().expect("found lock");
    found.sort_stable();
    assert!(
        found.is_empty(),
        "type-phase reject cases reach an internal error:\n{}",
        found.join("\n")
    );
}

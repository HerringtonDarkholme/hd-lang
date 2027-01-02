//! The specification's conformance suite, std's own tests and the examples of
//! the specification and the docs, through the compiler and both engines.
//!
//! The runner is hd (`selfhost/src/conformance`, built as
//! `selfhost/src/bin/conformance_stage.hd`): it chooses the cases, reads their
//! headers, judges what they do, compares the engines and writes the report.
//! This process runs its jobs beside each other, an instance of the runner per
//! case, and answers what each asks: the repository's files, a run of the
//! driver, and a run of a built program on Node (`conformance/node.rs`) or
//! hd's own engine (`conformance/native.rs`).
//!
//! Every indexed case must pass, except a case listed in the root
//! `KNOWN_FAILURES.tsv` for the judging engine. A listed case that passes
//! fails the test too, so the list stays exact. The CLI tier runs in
//! `tools/src/conformance/cli_suite.hd` under the same rule.
//!
//! | Variable | What it does |
//! | --- | --- |
//! | `HD_CONFORMANCE_ONLY=a,b` | takes the cases whose path or rule contains a part, and prints why each other than a pass is none. Only CI (`CI=true`) runs the suite without it, or with it more than half of the suite. Such a run starts from what the last ones compiled (`hd_testkit::Entries::keep`), except on CI. It also names std's modules (`std/`, `std-doc/`) and the places of the examples |
//! | `HD_CONFORMANCE_ENGINE` | `node`, the default; `native`, which runs each program on both engines, fails when they differ, and judges by `native`; `native-only`. Each engine runs a build made for it (`docs/compiler/optimizer.md` §5, Q3). Both need `--features native` |
//! | `HD_CONFORMANCE_PIPELINE` | `dev`, the default, or `optimized` |
//! | `HD_CONFORMANCE_CHECKED=1` | builds with the checked runtime (`docs/compiler/wasm.md` §23.24): a leak, a double free or a count change on a freed block panics `count-audit` |
//! | `HD_CONFORMANCE_TARGET` | `native` on `native`/`native-only` (default), `wasm32` on `node` (default), or explicit `wasm32`/`wasm64`/`native`, for the cases whose `# fixture-target:` allows it |
//! | `HD_CONFORMANCE_PHASE=runtime` | takes only the cases that run. The others only check, so one mode of CI has them |
//! | `HD_CONFORMANCE_TIER` | `lang` or `std`: takes only that tier's runtime cases, and reports their times |
//! | `HD_CONFORMANCE_SHARD=k/n` | takes the `k`th of `n` parts of those cases. CI's two are measured (`data/conformance-shards.tsv`) |
//! | `HD_CONFORMANCE_DETERMINISM` | builds each program again on the suite's store, once on one thread and once on eight, and fails unless both make the same bytes: `1` for every case, `k/n` for the `k`th of `n` parts by path hash, whatever the shard is, or `warm` for both builds on one thread. Those cases also audit each cache hit, once: the build again does, which hits all that the first one did |
//! | `HD_CONFORMANCE_WASM_DIGEST` | `record` keeps the hash of each module that a case runs, in `target/conformance-wasm-digests-<engine>-<pipeline>.tsv`, and `check` fails on any difference from it, which proves that a refactor leaves the emitted code alone |
//! | `HD_VERIFY` | verifies each body between the stages |
//! | `HD_TEST_TIMINGS=1` | logs each case's time, that of each of its builds by kind of task, and that in Node |
//! | `HD_TEST_JOBS` | the threads, by default one per core up to eight |
//! | `HD_CACHE` | keeps the native engine's machine code below it for a later run |
//!
//! Every build verifies the output of the ownership passes
//! (`selfhost/src/conformance/builds.hd`), so a pass that leaves a body broken
//! fails its case (#851).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hd_stages::testing::CONFORMANCE;
use hd_testkit::runner::{self, Answer};
use hd_testkit::stages::{self, Drives, shared_store};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "conformance/node.rs"]
mod node;
#[path = "conformance/run.rs"]
mod run;
use run::{Ran, Work};

#[cfg(feature = "native")]
#[path = "conformance/code_cache.rs"]
mod code_cache;
#[cfg(feature = "native")]
#[path = "conformance/native.rs"]
mod native;

/// What the runner asks (`selfhost/src/bin/conformance_stage.hd`), beside what
/// every suite does.
#[derive(Deserialize)]
#[serde(untagged)]
enum Ask {
    Own(Own),
    Driver(stages::Ask),
}

#[derive(Deserialize)]
enum Own {
    Run { wasm: (usize, u32), run: Run },
    Warm,
    Log { line: String },
    Clock,
    CodeCache,
    Times { run: usize },
}

#[derive(Deserialize)]
struct Run {
    engine: String,
    profile: Option<String>,
    work: Work,
}

/// What one job made so far.
struct Job {
    started: Instant,
    drives: Drives<'static>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

impl Job {
    fn answer(&mut self, ask: Ask, rest: &[u8]) -> Answer {
        let own = match ask {
            Ask::Own(own) => own,
            Ask::Driver(ask) => {
                let native: stages::Native = |_, _| Err("no engine".into());
                return runner::caught(|| self.drives.answer(native, ask, rest))?;
            }
        };
        let given = match own {
            Own::Run { wasm, run } => {
                let wasm = self.drives.blob(wasm.0, wasm.1)?;
                let started = Instant::now();
                let ran = runner::caught(|| on_engine(&wasm, &run))??;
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
                    "digest": format!("{:032x}", hd_base::hash128(&wrote).0),
                    "seconds": started.elapsed().as_secs_f64(),
                })
            }
            Own::Warm => {
                node::warm();
                Value::Null
            }
            Own::Log { line } => {
                eprintln!("{line}");
                Value::Null
            }
            Own::Clock => json!(self.started.elapsed().as_secs_f64()),
            #[cfg(feature = "native")]
            Own::CodeCache => return Ok(Some(code_cache::line().into_bytes())),
            #[cfg(not(feature = "native"))]
            Own::CodeCache => Value::Null,
            Own::Times { run } => json!(self.drives.counters(run)?.stage_ns),
        };
        Ok(Some(given.to_string().into_bytes()))
    }
}

fn on_engine(wasm: &[u8], run: &Run) -> Result<Ran, String> {
    match run.engine.as_str() {
        "node" => node::run(wasm, run.profile.as_deref(), &run.work),
        #[cfg(feature = "native")]
        "native" => native::run(wasm, run.profile.as_deref(), &run.work),
        other => Err(format!("this build of the tests has no engine {other}")),
    }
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
    json!({ "env": env, "native": cfg!(feature = "native"), "jobs": threads })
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
    let ask = |asked: &Value| {
        let mut job = Job {
            started: Instant::now(),
            drives: Drives::default(),
        };
        runner::job::<Value>(&CONFORMANCE, asked, &mut |request| {
            runner::serve(&root, request, &mut |ask, rest| job.answer(ask, rest))
        })
        .unwrap_or_else(|why| panic!("the conformance runner failed: {why}\n{asked:.300}"))
    };
    let result = |answer: Value| -> Value {
        let answer: Result<Value, String> = serde_json::from_value(answer).expect("a result");
        answer.unwrap_or_else(|why| panic!("conformance harness error: {why}"))
    };
    // A run of named cases starts from what the last ones stored, but for one
    // that compares its builds with those of an empty store.
    let set = |name: &str| std::env::var_os(name).is_some();
    let keeps = set("HD_CONFORMANCE_ONLY") && !set("HD_CONFORMANCE_DETERMINISM");
    let _kept = (keeps && hd_testkit::may_keep()).then(|| shared_store().inner().keep());
    let plan = json!({ "Plan": { "part": part, "given": given } });
    let plan = result(ask(&plan));
    // The stack that `hd` gives its command thread, under which the compiler
    // takes a chain of `grammar.limit.chain`'s 10,000 links.
    let stack = hd_driver::sched::pool::WORKER_STACK;
    // The drop of the native engine's code cache, after the run, writes its sizes.
    #[cfg(feature = "native")]
    let (stack, _code) = if plan["native"] == true {
        (stack.max(native::worker_stack()), code_cache::open())
    } else {
        (stack, None)
    };
    let items = plan["items"].as_array().expect("the plan's items");
    let order: Vec<usize> = Deserialize::deserialize(&plan["order"]).expect("the plan's order");
    let started = Instant::now();
    let ran = runner::beside(threads, Some(stack), &order, |i| {
        ask(&json!({ "Run": { "item": items[i], "given": given } }))
    });
    let seconds = started.elapsed().as_secs_f64();
    let finish = json!({
        "Finish": { "part": part, "given": given, "plan": plan, "ran": ran, "seconds": seconds }
    });
    let report: Report = serde_json::from_value(result(ask(&finish))).expect("a report");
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

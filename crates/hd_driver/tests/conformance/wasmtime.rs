//! Runs a module on Wasmtime, in this process. The engine's options follow the
//! build's level (`EngineConfig::pipeline`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

use hd_run::{Grants, HostSetup, Limits};
use hd_run_wasmtime::scenario::{Scenario, drive_scenario};
use hd_run_wasmtime::testing::{CaseRun, PropertyEngine, execute_case};
use hd_run_wasmtime::{
    EngineConfig, NativeBodyRunner, PreparedTest, RuntimeProfile, TestEngine, TestEnvironment,
    TestHostKind, TestPoolConfig,
};

use super::{OptLevel, Ran, Run, TestCase, Work, level};

fn setup() -> HostSetup {
    HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: Vec::new(),
        program: String::new(),
    }
}

/// Does what `run` says on `wasm`. A failure of the engine is an error, never a
/// run on Node.
pub fn run(wasm: &[u8], run: &Run) -> Result<Ran, String> {
    let config = EngineConfig::pipeline(level(run.optimized));
    let named = run.profile.as_deref();
    let profile = || RuntimeProfile::from_name(named.unwrap_or("default"));
    let failed = |why| format!("wasmtime: {why}");
    match &run.work {
        Work::Entry { scenario: None } => {
            let ran =
                hd_run_wasmtime::run_captured_with_profile(config, profile()?, wasm, &setup());
            let ran = ran.map_err(failed)?;
            Ok(Ran {
                status: i32::from(ran.status),
                stdout: ran.stdout,
                stderr: ran.stderr,
            })
        }
        Work::Entry {
            scenario: Some(name),
        } => {
            let scenario = match name.as_str() {
                "cancellation-cleanup" => Scenario::CancellationCleanup,
                "competing-drivers" => Scenario::CompetingDrivers,
                "reentrant-poll" => Scenario::ReentrantPoll,
                _ => return Err(format!("wasmtime drives no runtime scenario '{name}'")),
            };
            let ran = drive_scenario(config, profile()?, wasm, &setup(), scenario);
            let ran = ran.map_err(failed)?;
            Ok(Ran {
                status: ran.status,
                stdout: ran.stdout,
                stderr: ran.stderr,
            })
        }
        Work::Tests { cases } => {
            let profile = named.map(RuntimeProfile::from_name).transpose()?;
            let results = test_results(wasm, config, profile, cases)
                .map_err(|why| format!("wasmtime tests: {why}"))?;
            // The lines that the Node host prints.
            let lines: Vec<String> = results.iter().map(json_line).collect();
            Ok(Ran {
                status: 0,
                stdout: lines.join("\n").into_bytes(),
                stderr: Vec::new(),
            })
        }
    }
}

/// The result as the test host on Node writes it (`host/cases.ts`).
fn json_line(ran: &CaseRun) -> String {
    use std::fmt::Write as _;
    if ran.row == Some((0, 0)) {
        return format!("{{\"test\":{},\"row\":0,\"rows\":0}}", ran.test);
    }
    let stdout = serde_json::to_string(&ran.stdout).expect("serialize string");
    let stderr = serde_json::to_string(&ran.stderr).expect("serialize string");
    let mut line = format!(
        "{{\"test\":{},\"status\":{},\"trapped\":{},\"stdout\":{stdout},\"stderr\":{stderr},\"us\":{}",
        ran.test, ran.status, ran.trapped, ran.us
    );
    if let Some((row, rows)) = ran.row {
        write!(line, ",\"row\":{row},\"rows\":{rows}").expect("write string");
    }
    if let Some(panic) = &ran.panic {
        write!(
            line,
            ",\"category\":{},\"message\":{}",
            serde_json::to_string(&panic.category).expect("serialize string"),
            serde_json::to_string(&panic.message).expect("serialize string")
        )
        .expect("write string");
    }
    if let Some(failure) = &ran.failure {
        write!(
            line,
            ",\"failure\":{}",
            serde_json::to_string(failure).expect("serialize string")
        )
        .expect("write result");
    }
    for (key, text) in [
        ("input", &ran.input),
        ("notice", &ran.notice),
        ("overruns", &ran.overruns),
        ("shrink", &ran.shrink),
        ("skipped", &ran.skipped),
    ] {
        if let Some(text) = text {
            let text = serde_json::to_string(text).expect("serialize string");
            write!(line, ",\"{key}\":{text}").expect("write string");
        }
    }
    if !ran.frames.is_empty() {
        let frames: Vec<String> = ran
            .frames
            .iter()
            .map(|(f, off)| format!("[{f},{off}]"))
            .collect();
        write!(line, ",\"frames\":[{}]", frames.join(",")).expect("write string");
    }
    if !ran.snapshots.is_empty() {
        let records: Vec<String> = ran
            .snapshots
            .iter()
            .map(|r| serde_json::to_string(&r.text).expect("serialize string"))
            .collect();
        write!(
            line,
            ",\"updates\":{}",
            serde_json::to_string(&records.join("\n")).expect("serialize string")
        )
        .expect("write string");
    }
    line.push('}');
    line
}

fn pool(config: EngineConfig, spares: bool) -> Result<TestEngine, String> {
    let threads = hd_testkit::runner::threads(8);
    let workers = u32::try_from(threads).map_err(|_| "too many test workers")?;
    let shrink_spares = if spares { workers } else { 0 };
    TestEngine::new(
        config,
        TestPoolConfig {
            workers,
            shrink_spares,
        },
    )
}

/// The host that a case's kind has. A fixture's profile binds its integration
/// tests' rows as it binds a doc test's, the one kind that the engine takes a
/// profile for.
fn host_kind(profile: Option<RuntimeProfile>, test: &TestCase) -> TestHostKind {
    if let Some(profile) = profile {
        TestHostKind::Doc(profile)
    } else if test.file.starts_with("tests/$doc") {
        TestHostKind::Doc(RuntimeProfile::Default)
    } else if test.file.starts_with("tests/") {
        TestHostKind::Integration
    } else {
        TestHostKind::Unit
    }
}

fn test_results(
    wasm: &[u8],
    config: EngineConfig,
    profile: Option<RuntimeProfile>,
    cases: &[TestCase],
) -> Result<Vec<CaseRun>, String> {
    // A test process has one level.
    static ENGINE: OnceLock<Result<TestEngine, String>> = OnceLock::new();
    static PROPERTY: OnceLock<Result<PreparedTest, String>> = OnceLock::new();
    let engine = (ENGINE.get_or_init(|| pool(config, true)))
        .as_ref()
        .map_err(Clone::clone)?;
    let module = engine.compile(wasm)?;
    let kind = host_kind(profile, &cases[0]);
    if cases.iter().any(|test| host_kind(profile, test) != kind) {
        return Err("a conformance test program mixes host kinds".into());
    }
    let prepared = engine.prepare(&module, kind)?;
    let environment = TestEnvironment {
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        program: String::new(),
        children: Vec::new(),
    };
    // One property engine for the program's property cases, on a pool of its
    // own (`std.testing.engine`).
    let property = (PROPERTY.get_or_init(|| {
        let pool = pool(config, false)?;
        let module = pool.compile_image(hd_testkit::engine_wasm())?;
        pool.prepare(&module, TestHostKind::Unit)
    }))
    .as_ref()
    .map_err(Clone::clone)?;
    let mut engine = None;
    let mut results = Vec::new();
    for test in cases {
        let Some((export, init)) = test.run else {
            continue;
        };
        let case = hd_run_wasmtime::testing::TestCase {
            test: export,
            init,
            kind: test.kind.clone(),
            ..Default::default()
        };
        let mut runner =
            NativeBodyRunner::new(prepared.clone(), case.clone(), environment.clone(), setup());
        let prop = matches!(test.kind.as_str(), "it_prop" | "it_prop_with");
        if prop && engine.is_none() {
            engine = Some(Rc::new(RefCell::new(PropertyEngine::new(property)?)));
        }
        let engine = engine.clone().filter(|_| prop);
        execute_case(&case, &mut runner, engine, &mut |result| {
            results.push(result);
        })?;
    }
    Ok(results)
}

/// The code cache over `$HD_CACHE/obj` when `HD_CACHE` is set
/// (`docs/compiler/engines-and-test-runner.md` §18.2): a later run with the
/// same cache takes this run's machine code.
pub fn code_cache() -> Option<hd_run_wasmtime::CodeCache> {
    let dir = PathBuf::from(std::env::var_os("HD_CACHE")?);
    hd_run_wasmtime::install_code_cache(hd_cache::LooseStore::new(dir.join("obj")))
}

/// What the code cache did, for the runtime report.
pub fn code_cache_line() -> String {
    let stats = hd_run_wasmtime::code_cache_stats();
    format!(
        "code cache: {} functions reused, {} compiled",
        stats.hits, stats.compiled
    )
}

/// The stack that a thread needs to host a guest of either level.
pub fn worker_stack() -> usize {
    OptLevel::ALL
        .map(|level| hd_run_wasmtime::thread_stack(&EngineConfig::pipeline(level)))
        .into_iter()
        .max()
        .expect("a level")
}

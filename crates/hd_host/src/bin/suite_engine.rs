//! Runs programs on hd's own engine for the suites of the compiler
//! (`selfhost/src/suites/engines.hd`), which gives one process many of them, one
//! after another, over its standard input.
//!
//! A program comes as `host/conformance-worker.ts` takes one: the length of a
//! header in four bytes, the highest first, the header, which is JSON, and the
//! module; and its answer goes back the same way. `HD_TEST_ENGINE` names the
//! module of the property engine (`std.testing.engine`), and `HD_TEST_EXECUTABLE` the
//! suites' program, which writes the one that makes host calls for a case.

use std::cell::RefCell;
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use hd_host::scenario::{Scenario, drive_scenario};
use hd_host::testing::{CaseRun, PropertyEngine, TestCase, execute_case};
use hd_host::{
    EngineConfig, NativeBodyRunner, PreparedTest, RuntimeProfile, TestEngine, TestEnvironment,
    TestHostKind,
};
use hd_run::{Grants, HostSetup, Limits};
use serde::{Deserialize, Serialize};

/// What to run.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    id: u64,
    wasm_len: usize,
    /// The fixture hosts that it has beside the built-in ones.
    profile: Option<String>,
    /// How a host other than the built-in one drives the entry.
    scenario: Option<String>,
    /// The test cases to run, `test:init:kind` with commas between them; the entry
    /// without.
    tests: Option<String>,
    /// The file of the first of them.
    file: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    id: u64,
    status: i32,
    stdout_len: usize,
    stderr_len: usize,
}

/// What a program wrote, and its status.
struct Ran {
    status: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// The status of a program that the engine does not take; its standard error says
/// why.
const REFUSED: i32 = -1;

fn main() -> io::Result<()> {
    // A case starts the program that it runs in, as any other that prints help.
    if std::env::args().any(|arg| arg == "--help") {
        println!("usage: suite-engine, started by scripts/hd-suites.sh");
        return Ok(());
    }
    #[cfg(unix)]
    hd_host::served::offer(serving);
    // The guest's stack is this thread's.
    let stack = hd_host::thread_stack(&EngineConfig::default());
    // cost: one thread for the process.
    let runs = std::thread::Builder::new().stack_size(stack).spawn(serve)?;
    runs.join().expect("a program does not stop the engine")
}

/// The image of the program that makes the host calls of a case built for memory of its own,
/// once a case needed it.
#[cfg(unix)]
static SERVING: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// It, of the module that the suites' program writes (`suites serving`).
#[cfg(unix)]
fn serving() -> Result<hd_run::artifact::Native, String> {
    let made = SERVING.get_or_init(|| {
        let suites = std::env::var_os("HD_TEST_EXECUTABLE").ok_or("no HD_TEST_EXECUTABLE")?;
        let property = std::env::var_os("HD_TEST_ENGINE").ok_or("no HD_TEST_ENGINE")?;
        let kept = Path::new(&property).parent().unwrap_or(Path::new("."));
        let at = kept.join(format!("serving-{}.wasm", std::process::id()));
        let why = |e: io::Error| format!("the program that serves: {e}");
        // cost: one process for the process, at the first test that needs it.
        let made = std::process::Command::new(suites)
            .arg("serving")
            .arg(&at)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(why)?;
        if !made.status.success() {
            return Err(String::from_utf8_lossy(&made.stderr).trim().to_owned());
        }
        let wasm = std::fs::read(&at).map_err(why)?;
        let _ = std::fs::remove_file(&at);
        hd_host::testing::serving::image(wasm, kept)
    });
    hd_run::artifact::Native::open(made.as_ref().map_err(Clone::clone)?)
}

fn serve() -> io::Result<()> {
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    loop {
        let mut length = [0; 4];
        match input.read_exact(&mut length) {
            Ok(()) => {}
            Err(end) if end.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(why) => return Err(why),
        }
        let mut header = vec![0; u32::from_be_bytes(length) as usize];
        input.read_exact(&mut header)?;
        let header: Header = serde_json::from_slice(&header)?;
        let mut wasm = vec![0; header.wasm_len];
        input.read_exact(&mut wasm)?;
        let ran = run(&wasm, &header).unwrap_or_else(|why| Ran {
            status: REFUSED,
            stdout: Vec::new(),
            stderr: why.into_bytes(),
        });
        let reply = serde_json::to_vec(&Reply {
            id: header.id,
            status: ran.status,
            stdout_len: ran.stdout.len(),
            stderr_len: ran.stderr.len(),
        })?;
        let length = u32::try_from(reply.len()).expect("a header is short");
        for part in [&length.to_be_bytes()[..], &reply, &ran.stdout, &ran.stderr] {
            output.write_all(part)?;
        }
        output.flush()?;
    }
}

fn setup() -> HostSetup {
    HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: Vec::new(),
        program: String::new(),
    }
}

/// Runs `wasm` as `header` says. A failure of the engine is an error.
fn run(wasm: &[u8], header: &Header) -> Result<Ran, String> {
    let named = header.profile.as_deref();
    let profile = || RuntimeProfile::from_name(named.unwrap_or("default"));
    let failed = |why| format!("native: {why}");
    let linked = |config| EngineConfig {
        linked: true,
        ..config
    };
    if let Some(tests) = &header.tests {
        let profile = named.map(RuntimeProfile::from_name).transpose()?;
        let kind = host_kind(profile, header.file.as_deref().unwrap_or_default());
        let results = test_results(wasm, linked(EngineConfig::default()), kind, &cases(tests)?)
            .map_err(|why| format!("native tests: {why}"))?;
        // The lines that the Node host prints.
        let lines: Vec<String> = results.iter().map(json_line).collect();
        return Ok(Ran {
            status: 0,
            stdout: lines.join("\n").into_bytes(),
            stderr: Vec::new(),
        });
    }
    let Some(name) = &header.scenario else {
        // Compiled as `hd run` compiles it, without the epoch checks that a
        // scenario's deadline and a test's time limit need.
        let config = linked(EngineConfig::run(None, false));
        let ran = hd_host::run_captured_with_profile(config, profile()?, wasm, &setup());
        let ran = ran.map_err(failed)?;
        return Ok(Ran {
            status: i32::from(ran.status),
            stdout: ran.stdout,
            stderr: ran.stderr,
        });
    };
    let scenario = match name.as_str() {
        "cancellation-cleanup" => Scenario::CancellationCleanup,
        "competing-drivers" => Scenario::CompetingDrivers,
        "reentrant-poll" => Scenario::ReentrantPoll,
        _ => return Err(format!("native drives no runtime scenario '{name}'")),
    };
    let config = linked(EngineConfig::default());
    let ran = drive_scenario(config, profile()?, wasm, &setup(), scenario).map_err(failed)?;
    Ok(Ran {
        status: ran.status,
        stdout: ran.stdout,
        stderr: ran.stderr,
    })
}

/// The cases that `tests` names.
fn cases(tests: &str) -> Result<Vec<TestCase>, String> {
    let case = |text: &str| {
        let mut parts = text.splitn(3, ':');
        let mut number = || parts.next()?.parse().ok();
        let (test, init) = (number()?, number()?);
        Some(TestCase {
            test,
            init,
            kind: parts.next()?.to_owned(),
            ..Default::default()
        })
    };
    let all = tests.split(',').filter(|text| !text.is_empty()).map(case);
    all.collect::<Option<_>>()
        .ok_or_else(|| format!("no test cases: {tests}"))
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

/// The host that a case's kind has. A fixture's profile binds its integration
/// tests' rows as it binds a doc test's, the one kind that the engine takes a
/// profile for.
fn host_kind(profile: Option<RuntimeProfile>, file: &str) -> TestHostKind {
    if let Some(profile) = profile {
        TestHostKind::Doc(profile)
    } else if file.starts_with("tests/$doc") {
        TestHostKind::Doc(RuntimeProfile::Default)
    } else if file.starts_with("tests/") {
        TestHostKind::Integration
    } else {
        TestHostKind::Unit
    }
}

fn test_results(
    wasm: &[u8],
    config: EngineConfig,
    kind: TestHostKind,
    cases: &[TestCase],
) -> Result<Vec<CaseRun>, String> {
    static ENGINE: OnceLock<Result<TestEngine, String>> = OnceLock::new();
    static PROPERTY: OnceLock<Result<PreparedTest, String>> = OnceLock::new();
    let engine = (ENGINE.get_or_init(|| TestEngine::new(config)))
        .as_ref()
        .map_err(Clone::clone)?;
    let module = engine.compile(wasm)?;
    let prepared = engine.prepare(&module, kind)?;
    let environment = TestEnvironment {
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        program: String::new(),
        children: Vec::new(),
    };
    // One property engine for the program's property cases.
    let property = || {
        (PROPERTY.get_or_init(|| {
            let at = std::env::var_os("HD_TEST_ENGINE").ok_or("no HD_TEST_ENGINE")?;
            let wasm = std::fs::read(&at).map_err(|e| format!("{}: {e}", at.display()))?;
            engine.prepare(&engine.compile(&wasm)?, TestHostKind::Unit)
        }))
        .as_ref()
        .map_err(Clone::clone)
    };
    let mut values = None;
    let mut results = Vec::new();
    for case in cases {
        let mut runner =
            NativeBodyRunner::new(prepared.clone(), case.clone(), environment.clone(), setup());
        let prop = matches!(case.kind.as_str(), "it_prop" | "it_prop_with");
        if prop && values.is_none() {
            values = Some(Rc::new(RefCell::new(PropertyEngine::new(property()?)?)));
        }
        let values = values.clone().filter(|_| prop);
        execute_case(case, &mut runner, values, &mut |result| {
            results.push(result);
        })?;
    }
    Ok(results)
}

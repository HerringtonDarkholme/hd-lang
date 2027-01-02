//! Runs programs on hd's own engine for the suites of the compiler
//! (`selfhost/src/suites/engines.hd`), which gives one process many of them, one
//! after another, over its standard input.
//!
//! A program comes as `host/conformance-worker.ts` takes one: the length of a
//! header in four bytes, the highest first, the header, which is JSON, and the
//! module; and its answer goes back the same way. The state of a test case is that
//! program's, as it is `hd`'s (`selfhost/src/command/test_bodies.hd`), so what the
//! case's worker says goes before the answer, in answers of its own. `HD_TEST_EXECUTABLE`
//! names that program, which also writes the one that makes host calls for a case, kept
//! beside the module `HD_TEST_ENGINE`.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use hd_host::given::{self, Answer};
use hd_host::scenario::{Step, drive_steps};
use hd_host::testing::{Talk, TestCase};
use hd_host::{EngineConfig, NativeBodyRunner, TestEngine, TestEnvironment, TestHostKind};
use hd_run::{Grants, HostSetup, Limits};
use serde::{Deserialize, Serialize};

/// What to run.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    id: u64,
    wasm_len: usize,
    /// The imports that the suites' program answers itself, each a module and a name.
    given: Vec<(String, String)>,
    /// What to do in place of a run of the entry: `poll N`, `cancel` or `cleanup`.
    steps: Vec<String>,
    /// The test cases to run, `test:init:kind` with commas between them; the entry
    /// without.
    tests: Option<String>,
    /// The file of the first of them.
    file: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    id: u64,
    /// The length of the message of a test case that follows. Another reply comes
    /// after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    said_len: Option<usize>,
    /// A call of an import that the suites' program gives. Another reply comes after
    /// its answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    called: Option<Called>,
    /// What the steps gave.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    values: Vec<i32>,
    status: i32,
    stdout_len: usize,
    stderr_len: usize,
}

#[derive(Serialize)]
struct Called {
    module: String,
    name: String,
    /// Its parameters, which a `.finish` has of its `.start`.
    params: Vec<i64>,
}

/// What a program wrote, what its steps gave, and its status.
#[derive(Default)]
struct Ran {
    values: Vec<i32>,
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
        hd_host::testing::serving::image(&wasm, kept)
    });
    hd_run::artifact::Native::open(made.as_ref().map_err(Clone::clone)?)
}

fn serve() -> io::Result<()> {
    let mut input = io::stdin();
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
            stderr: why.into_bytes(),
            ..Ran::default()
        });
        let reply = Reply {
            id: header.id,
            values: ran.values,
            status: ran.status,
            stdout_len: ran.stdout.len(),
            stderr_len: ran.stderr.len(),
            ..Reply::default()
        };
        answer(&reply, &[&ran.stdout, &ran.stderr])?;
    }
}

/// Writes `reply`, and `parts` after it.
fn answer(reply: &Reply, parts: &[&[u8]]) -> io::Result<()> {
    let reply = serde_json::to_vec(reply)?;
    let length = u32::try_from(reply.len()).expect("a header is short");
    let mut output = io::stdout().lock();
    output.write_all(&length.to_be_bytes())?;
    output.write_all(&reply)?;
    for part in parts {
        output.write_all(part)?;
    }
    output.flush()
}

/// Writes `reply` and `parts`, and reads what the suites' program answers: its length in
/// four bytes, the lowest first, and the answer. A program's threads ask one at a time.
fn asked(reply: &Reply, parts: &[&[u8]]) -> Result<Vec<u8>, String> {
    static ASKING: Mutex<()> = Mutex::new(());
    let _one = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
    let ask = || {
        answer(reply, parts)?;
        let mut input = io::stdin();
        let mut length = [0; 4];
        input.read_exact(&mut length)?;
        let mut answer = vec![0; u32::from_le_bytes(length) as usize];
        input.read_exact(&mut answer)?;
        Ok(answer)
    };
    ask().map_err(|why: io::Error| format!("no answer: {why}"))
}

/// What the suites' program (`selfhost/src/suites/fixtures.hd`) answers a call.
fn given(module: &str, name: &str, params: Vec<i64>) -> Result<Answer, String> {
    let called = Called {
        module: module.to_owned(),
        name: name.to_owned(),
        params,
    };
    let mut answer = asked(
        &Reply {
            called: Some(called),
            ..Reply::default()
        },
        &[],
    )?;
    Ok(match answer.first() {
        Some(0) => Answer::Done,
        Some(1) => Answer::Bytes(answer.split_off(1)),
        Some(2) => Answer::Argument,
        Some(3) => Answer::NextPoll,
        Some(4) => Answer::Never,
        _ => return Err(String::from_utf8_lossy(answer.get(1..).unwrap_or_default()).into()),
    })
}

/// The program that started this one has the state of the test cases of the run `.0`.
struct Suite(u64);

impl Suite {
    fn saying(&self, message: &[u8]) -> Reply {
        Reply {
            id: self.0,
            said_len: Some(message.len()),
            ..Reply::default()
        }
    }
}

impl Talk for Suite {
    fn tell(&mut self, message: Vec<u8>) {
        // ruled out: that program waits for the answer.
        answer(&self.saying(&message), &[&message]).expect("the suites' program hears");
    }

    fn ask(&mut self, message: Vec<u8>) -> Result<Vec<u8>, String> {
        asked(&self.saying(&message), &[&message])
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
    given::give(&header.given, given);
    let failed = |why| format!("native: {why}");
    let linked = |config| EngineConfig {
        linked: true,
        ..config
    };
    if let Some(tests) = &header.tests {
        let kind = host_kind(
            !header.given.is_empty(),
            header.file.as_deref().unwrap_or_default(),
        );
        run_cases(
            wasm,
            linked(EngineConfig::default()),
            kind,
            header.id,
            &cases(tests)?,
        )
        .map_err(|why| format!("native tests: {why}"))?;
        return Ok(Ran::default());
    }
    if header.steps.is_empty() {
        // Compiled as `hd run` compiles it, without the epoch checks that a
        // scenario's deadline and a test's time limit need.
        let config = linked(EngineConfig::run(None, false));
        let ran = hd_host::run_captured(config, wasm, &setup());
        let ran = ran.map_err(failed)?;
        return Ok(Ran {
            status: i32::from(ran.status),
            stdout: ran.stdout,
            stderr: ran.stderr,
            ..Ran::default()
        });
    }
    let step = |step: &String| match step.split_once(' ') {
        Some(("poll", driver)) => driver.parse().ok().map(Step::Poll),
        None if step == "cancel" => Some(Step::Cancel),
        None if step == "cleanup" => Some(Step::Cleanup),
        _ => None,
    };
    let steps: Option<Vec<Step>> = header.steps.iter().map(step).collect();
    let steps = steps.ok_or_else(|| format!("native has no such steps: {:?}", header.steps))?;
    let config = linked(EngineConfig::default());
    let ran = drive_steps(config, wasm, &setup(), &steps).map_err(failed)?;
    Ok(Ran {
        values: ran.values,
        status: ran.trapped.unwrap_or_default().into(),
        stdout: ran.stdout,
        stderr: ran.stderr,
    })
}

/// The cases that `tests` names.
fn cases(tests: &str) -> Result<Vec<TestCase>, String> {
    let case = |(place, text): (u32, &str)| {
        let mut parts = text.splitn(3, ':');
        let mut number = || parts.next()?.parse().ok();
        let (test, init) = (number()?, number()?);
        Some(TestCase {
            place,
            test,
            init,
            table: parts.next()? == "it_each",
            ..TestCase::default()
        })
    };
    let named = tests.split(',').filter(|text| !text.is_empty());
    let all = (0..).zip(named).map(case);
    all.collect::<Option<_>>()
        .ok_or_else(|| format!("no test cases: {tests}"))
}

/// The host that a case's kind has: a unit test would get none of the imports that are
/// `given`.
fn host_kind(given: bool, file: &str) -> TestHostKind {
    if given || file.starts_with("tests/$doc") {
        TestHostKind::Doc
    } else if file.starts_with("tests/") {
        TestHostKind::Integration
    } else {
        TestHostKind::Unit
    }
}

fn run_cases(
    wasm: &[u8],
    config: EngineConfig,
    kind: TestHostKind,
    run: u64,
    cases: &[TestCase],
) -> Result<(), String> {
    static ENGINE: OnceLock<Result<TestEngine, String>> = OnceLock::new();
    let engine = (ENGINE.get_or_init(|| TestEngine::new(config)))
        .as_ref()
        .map_err(Clone::clone)?;
    let prepared = engine.prepare(&engine.compile(wasm)?, kind)?;
    let environment = TestEnvironment {
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        program: String::new(),
        children: Vec::new(),
    };
    for &case in cases {
        let talk = Box::new(Suite(run));
        NativeBodyRunner::new(prepared.clone(), case, talk, environment.clone(), setup()).run()?;
    }
    Ok(())
}

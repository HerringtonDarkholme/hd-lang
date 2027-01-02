//! Runs programs on hd's own engine for the suites of the compiler
//! (`selfhost/src/suites/engines.hd`), which gives one process many of them, one
//! after another, over its standard input.
//!
//! A program comes as `host/conformance-worker.ts` takes one: the length of a
//! header in four bytes, the highest first, the header, which is JSON, and the
//! module; and its answer goes back the same way. The state of a test case is that
//! program's, as it is `hd`'s (`selfhost/src/command/test_bodies.hd`), so what the
//! case's worker says goes before the answer, in answers of its own.

use std::io::{self, Read, Write};
use std::sync::OnceLock;

use hd_host::scenario::{Scenario, drive_scenario};
use hd_host::testing::{Talk, TestCase};
use hd_host::{
    EngineConfig, NativeBodyRunner, RuntimeProfile, TestEngine, TestEnvironment, TestHostKind,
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

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    id: u64,
    /// The length of the message of a test case that follows. Another reply comes
    /// after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    said_len: Option<usize>,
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
    // The guest's stack is this thread's.
    let stack = hd_host::thread_stack(&EngineConfig::default());
    let serving = std::thread::Builder::new().stack_size(stack).spawn(serve)?;
    serving.join().expect("a program does not stop the engine")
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
            stdout: Vec::new(),
            stderr: why.into_bytes(),
        });
        let reply = Reply {
            id: header.id,
            said_len: None,
            status: ran.status,
            stdout_len: ran.stdout.len(),
            stderr_len: ran.stderr.len(),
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

/// The program that started this one has the state of the test cases of the run `.0`.
struct Suite(u64);

impl Talk for Suite {
    fn tell(&mut self, message: Vec<u8>) {
        let reply = Reply {
            id: self.0,
            said_len: Some(message.len()),
            ..Reply::default()
        };
        // ruled out: that program waits for the answer.
        answer(&reply, &[&message]).expect("the suites' program hears");
    }

    fn ask(&mut self, message: Vec<u8>) -> Result<Vec<u8>, String> {
        self.tell(message);
        let mut input = io::stdin();
        let mut length = [0; 4];
        let mut answer = Vec::new();
        input
            .read_exact(&mut length)
            .and_then(|()| {
                answer.resize(u32::from_le_bytes(length) as usize, 0);
                input.read_exact(&mut answer)
            })
            .map_err(|why| format!("no answer: {why}"))?;
        Ok(answer)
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
        run_cases(
            wasm,
            linked(EngineConfig::default()),
            kind,
            header.id,
            &cases(tests)?,
        )
        .map_err(|why| format!("native tests: {why}"))?;
        return Ok(Ran {
            status: 0,
            stdout: Vec::new(),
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

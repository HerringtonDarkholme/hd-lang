//! Plain hd stage cases and separate generated baselines.
//! `HD_BLESS=1` updates only `tests/baselines/`.

use hd_testkit::stages::node_host::{self, Ran};
use hd_testkit::stages::{Build, Program, program_wasm};
use std::path::Path;
use std::time::Duration;

#[cfg(feature = "native")]
use {serde_json::Value, std::collections::BTreeMap};

#[cfg(feature = "native")]
#[path = "conformance/native.rs"]
mod native;
#[cfg(feature = "native")]
#[path = "conformance/run.rs"]
mod run;

/// The fields of a test case's record in the order that the Node host writes
/// them (`host/cases.ts`).
#[cfg(feature = "native")]
const FIELDS: [&str; 11] = [
    "test", "row", "rows", "input", "notice", "shrink", "overruns", "status", "trapped", "stdout",
    "stderr",
];

/// Runs a module made for hd's own engine, or its test cases
/// (`test:init:kind,...`), whose records are without what changes from run to
/// run, as the shared Node host's are (`host/stage-host.ts`).
#[cfg(feature = "native")]
fn on_native(wasm: &[u8], tests: Option<&str>) -> Result<Ran, String> {
    let case = |one: &str| {
        let mut parts = one.splitn(3, ':');
        let mut number = || parts.next()?.parse().ok();
        let run = Some((number()?, number()?));
        Some(run::TestCase {
            file: String::new(),
            kind: parts.next()?.to_owned(),
            ignored: false,
            expect_panic: None,
            run,
        })
    };
    let work = match tests {
        None => run::Work::Entry { scenario: None },
        Some(tests) => run::Work::Tests {
            cases: (tests.split(',').map(case).collect::<Option<_>>()).ok_or("no test cases")?,
        },
    };
    // The guest's stack is a thread's.
    // cost: one thread for each program.
    let ran = std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(native::worker_stack());
        let thread = thread.spawn_scoped(scope, || native::run(wasm, None, &work));
        let ended = thread.map_err(|e| e.to_string())?.join();
        ended.map_err(|_| "the native engine panicked".to_owned())?
    })?;
    let mut stdout = ran.stdout;
    if tests.is_some() {
        let mut stable = Vec::new();
        for line in stdout.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let mut record: BTreeMap<String, Value> =
                serde_json::from_slice(line).map_err(|e| e.to_string())?;
            record.remove("us");
            record.remove("frames");
            let named = FIELDS.map(|name| record.remove(name).map(|value| (name.into(), value)));
            let fields: Vec<String> = (named.into_iter().flatten().chain(record))
                .map(|(name, value)| format!("{}:{value}", Value::from(name)))
                .collect();
            stable.extend(format!("{{{}}}\n", fields.join(",")).into_bytes());
        }
        stdout = stable;
    }
    Ok(Ran {
        // Its low 8 bits, as a process exit reports it.
        exit: ran.status.to_le_bytes()[0],
        stdout,
        stderr: ran.stderr,
    })
}

#[cfg(not(feature = "native"))]
fn on_native(_: &[u8], _: Option<&str>) -> Result<Ran, String> {
    Err("a native build runs on hd's own engine: test with `--features native`".into())
}

/// The folders below this crate's that have `cases`, one for each test below.
const SUITES: [&str; 3] = ["tests", "tests/syntax", "tests/wasm"];

fn run_suite(suite: &str) {
    let folder = |suite: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join(suite);
    hd_testkit::stages::run_dir(&folder(suite), &SUITES.map(folder), on_native);
}

/// Whether `HD_STAGE_ONLY` names the cases to run, and with it all that runs.
fn is_narrowed() -> bool {
    std::env::var_os("HD_STAGE_ONLY").is_some()
}

#[test]
fn stage_fixtures_match() {
    run_suite("tests");
    // Every `stdout` case of the target shares one Node host; another
    // starts only after one crashed or overran. A run narrowed by
    // HD_STAGE_ONLY may select no `stdout` case and start none.
    let (starts, crashes) = node_host::starts();
    let least = usize::from(!is_narrowed());
    assert!(
        (least..=1 + crashes).contains(&starts),
        "{starts} Node hosts started after {crashes} crashes"
    );
}

/// The syntax cases: a text's tokens, its tree and what recovery makes of an
/// error.
#[test]
fn syntax_fixtures_match() {
    run_suite("tests/syntax");
}

/// The cases of the linear-memory backend, most of them the code it emits.
#[test]
fn wasm_fixtures_match() {
    run_suite("tests/wasm");
}

/// What a lone `node host/run.ts` run of `wasm` does.
fn lone_run(wasm: &[u8], name: &str) -> Ran {
    let path =
        std::env::temp_dir().join(format!("hd-stage-lone-{}-{name}.wasm", std::process::id()));
    std::fs::write(&path, wasm).expect("write the program");
    let ran = hd_testkit::node::command()
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
        .arg(&path)
        .output()
        .expect("node");
    let _ = std::fs::remove_file(&path);
    let exit = ran.status.code().expect("no signal ends it");
    Ran {
        exit: u8::try_from(exit).expect("a status"),
        stdout: ran.stdout,
        stderr: ran.stderr,
    }
}

/// What the program of `text` does on the shared host, and its module.
fn shared_run(text: &str, limit: Duration) -> (Result<Ran, String>, Vec<u8>) {
    let program = Program::new(text).expect("program");
    let wasm = program_wasm(&program, Build::default()).expect("builds");
    (node_host::run(&wasm, &[], limit), wasm)
}

fn ended(exit: u8, stdout: &str, stderr: &str) -> Ran {
    Ran {
        exit,
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

const LIMIT: Duration = Duration::from_mins(1);
const PANICS: &str = include_str!("programs/stages/panics.hd");
const PRINTS: &str = include_str!("programs/stages/prints.hd");
const GLOBAL: &str = include_str!("programs/stages/global.hd");

#[test]
fn the_shared_host_answers_as_a_lone_run_and_keeps_no_state_between_runs() {
    if is_narrowed() {
        return;
    }
    let expected = [
        (
            PANICS,
            ended(3, "before\n", "panic: explicit-panic: stopped here\n"),
        ),
        (PRINTS, ended(0, "one\n", "two\n")),
        // The second run of the same program sees its own fresh global.
        (GLOBAL, ended(0, "3\n", "")),
        (GLOBAL, ended(0, "3\n", "")),
    ];
    for (k, (text, expected)) in expected.into_iter().enumerate() {
        let (shared, wasm) = shared_run(text, LIMIT);
        assert_eq!(shared.as_ref(), Ok(&expected), "run {k}");
        assert_eq!(lone_run(&wasm, &k.to_string()), expected, "run {k}");
    }
}

#[test]
fn a_run_that_overruns_fails_alone_and_the_next_gets_a_new_host() {
    if is_narrowed() {
        return;
    }
    let spin = include_str!("programs/stages/spin.hd");
    let (failed, _) = shared_run(spin, Duration::from_millis(500));
    assert!(
        failed.as_ref().is_err_and(|e| e.contains("did not end")),
        "{failed:?}"
    );
    let (next, _) = shared_run(PRINTS, LIMIT);
    assert_eq!(next, Ok(ended(0, "one\n", "two\n")));
}

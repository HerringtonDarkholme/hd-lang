//! Plain hd stage cases and separate generated baselines.
//! `HD_BLESS=1` updates only `tests/baselines/`.

use hd_testkit::stages::node_host::{self, Ran};
use hd_testkit::stages::{Build, Program, program_wasm};
use std::time::Duration;

#[test]
fn stage_fixtures_match() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    hd_testkit::stages::run_dir(&dir);
    // Every `stdout` case of the target shares one Node host; another
    // starts only after one crashed or overran. A run narrowed by
    // HD_STAGE_ONLY may select no `stdout` case and start none.
    let (starts, crashes) = node_host::starts();
    let least = usize::from(std::env::var_os("HD_STAGE_ONLY").is_none());
    assert!(
        (least..=1 + crashes).contains(&starts),
        "{starts} Node hosts started after {crashes} crashes"
    );
}

/// The syntax cases: a text's tokens, its tree and what recovery makes of an
/// error.
#[test]
fn syntax_fixtures_match() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/syntax");
    hd_testkit::stages::run_dir(&dir);
}

/// The cases of the linear-memory backend, most of them the code it emits.
#[test]
fn wasm_fixtures_match() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wasm");
    hd_testkit::stages::run_dir(&dir);
}

/// What a lone `node host/run.ts` run of `wasm` does.
fn lone_run(wasm: &[u8], name: &str) -> Ran {
    let path =
        std::env::temp_dir().join(format!("hd-stage-lone-{}-{name}.wasm", std::process::id()));
    std::fs::write(&path, wasm).expect("write the program");
    let ran = hd_testkit::node::command()
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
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
    let spin = include_str!("programs/stages/spin.hd");
    let (failed, _) = shared_run(spin, Duration::from_millis(500));
    assert!(
        failed.as_ref().is_err_and(|e| e.contains("did not end")),
        "{failed:?}"
    );
    let (next, _) = shared_run(PRINTS, LIMIT);
    assert_eq!(next, Ok(ended(0, "one\n", "two\n")));
}

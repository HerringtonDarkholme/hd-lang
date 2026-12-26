//! Durable runs on the command line (`hd --durable FILE`, `hd run
//! --durable`, `hd resume`): a run stopped by Ctrl-C or its time limit
//! stays resumable, a resume replays silently and ends with the program's
//! status, the pinned configuration holds, and each refusal exits 1 with
//! one diagnostic. An ordinary run writes nothing under `.hd/runs`.

use std::io::{BufRead as _, BufReader};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use hd_base::SliceSort as _;
use hd_run::durable::{End, Event, StepOutcome};
use hd_testkit::Scratch;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

/// Prints `charge`, waits 1.5 s, prints `remind` and exits with 7.
const CHARGE: &str = include_str!("../command/programs/durable_runs/charge.hd");

/// Prints `ready`, then waits ten minutes.
const WAITING: &str = include_str!("../command/programs/durable_runs/waiting.hd");

/// Prints `done`.
const QUICK: &str = include_str!("../command/programs/durable_runs/quick.hd");

/// Prints `ready`, waits 1.5 s, then prints its arguments and the text of
/// `note.txt`, or that it cannot read it.
const PINNED: &str = include_str!("../command/programs/durable_runs/pinned.hd");

/// Panics after one call.
const FAILING: &str = include_str!("../command/programs/durable_runs/failing.hd");

/// Runs a step that sleeps, reads `note.txt` and prints its arguments,
/// beside a task that prints `sibling` meanwhile.
const STEP_BESIDE: &str = include_str!("../command/programs/durable_runs/step_beside.hd");

/// Prints `before`, then runs a step that panics.
const STEP_PANICS: &str = include_str!("../command/programs/durable_runs/step_panics.hd");

/// Prints `before`, then runs a step that prints `step start`, waits
/// 1.5 s and prints `step end`.
const STEP_SLOW: &str = include_str!("../command/programs/durable_runs/step_slow.hd");

/// Runs a step, prints `ready 40`, waits 1.5 s and prints `after`.
const STEP_DONE: &str = include_str!("../command/programs/durable_runs/step_done.hd");

/// Runs a step that returns a remote reference, prints what a call
/// through it returns as `live ...`, waits 1.5 s and prints the next
/// call's as `after ...`.
const STEP_REFERENCE: &str = include_str!("../command/programs/durable_runs/step_reference.hd");

/// Prints `before`, then runs a step whose captures hold a remote
/// reference.
const STEP_CAPTURES_REFERENCE: &str =
    include_str!("../command/programs/durable_runs/step_captures_reference.hd");

/// Prints `before`, then runs a step under a `$.with` provider of `Tag`.
const STEP_WITH_PROVIDER: &str =
    include_str!("../command/programs/durable_runs/step_with_provider.hd");

/// Runs a step under `$.with(Clock=$.use(Clock))`, the run's own
/// provider, and prints `slept`.
const STEP_OWN_PROVIDER: &str =
    include_str!("../command/programs/durable_runs/step_own_provider.hd");

/// Prints `before`, then runs a step that starts another step.
const STEP_NESTED: &str = include_str!("../command/programs/durable_runs/step_nested.hd");

/// Two steps under `join!`, one quick and one slow, whose branches log
/// the order their results came in.
const STEP_JOIN: &str = include_str!("../command/programs/durable_runs/step_join.hd");

/// Two steps of one name, the second slow, that return their keys.
const STEP_KEY: &str = include_str!("../command/programs/durable_runs/step_key.hd");

/// Two `@step` functions: `charge!` prints `charge ran` and returns its
/// key and argument; `confirm!` waits 1.5 s and returns its argument
/// confirmed. `main!` prints `charged` between them, then the result.
const STEP_FUNCTION: &str = include_str!("../command/programs/durable_runs/step_function.hd");

/// Prints `before`, then runs an `@step` function whose recursion never
/// ends.
const STEP_STACK: &str = include_str!("../command/programs/durable_runs/step_stack.hd");

/// Prints `before`, then runs an `@step` function that reserves more
/// bytes than the address space has room for.
const STEP_HEAP: &str = include_str!("../command/programs/durable_runs/step_heap.hd");

/// Five test cases that hold when a step runs in place: one for each
/// difference of a step instance (`docs/compiler/durable-runs.md`,
/// "Steps"), and a nested step.
const STEP_TESTS: &str = include_str!("../command/programs/durable_runs/step_tests.hd");

/// A package `shop` whose `src/main.hd` is `program`.
pub(crate) fn package(name: &str, program: &str) -> Scratch {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &format!("durable-{name}"));
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(
        dir.join("hd.toml"),
        "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\nClock = true\nArgs = true\nFsRead = true\n",
    )
    .expect("hd.toml");
    std::fs::write(dir.join("src/main.hd"), program).expect("main.hd");
    dir
}

pub(crate) fn work(name: &str, program: &str) -> Scratch {
    let dir = Scratch::new(env!("CARGO_TARGET_TMPDIR"), &format!("durable-{name}"));
    std::fs::write(dir.join("main.hd"), program).expect("write the program");
    dir
}

fn hd(dir: &Scratch) -> Command {
    crate::hd_cmd(dir.path(), &dir.cache())
}

pub(crate) fn run(dir: &Scratch, args: &[&str]) -> Output {
    hd(dir).args(args).output().expect("run hd")
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The ids under `root`'s `.hd/runs`.
fn ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join(".hd/runs")).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect()
        },
    );
    ids.sort_stable();
    ids
}

/// The one id `out`'s standard error announced.
pub(crate) fn announced(out: &str) -> String {
    out.lines()
        .find_map(|l| l.strip_prefix("durable run "))
        .and_then(|rest| rest.split(';').next())
        .unwrap_or_else(|| panic!("no id announced: {out}"))
        .to_owned()
}

/// Asserts `out` is a refusal: status 1 and one `error:` line.
pub(crate) fn refused(out: &Output, says: &str) {
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "one diagnostic: {stderr}");
    assert!(
        stderr.starts_with("error: ") && stderr.contains(says),
        "{says}: {stderr}"
    );
}

/// A durable run of `main.hd` in `dir`, once it has printed `first` and
/// journaled the wait after it: the line's call and its result, then the
/// wait's call.
fn start(dir: &Scratch, first: &str) -> (std::process::Child, String) {
    start_in(
        dir,
        dir,
        &["--engine", "wasmtime", "--durable", "main.hd"],
        (first, 3),
    )
}

/// `hd ARGS` in `cwd`, started in its own process group, once the
/// program has printed `first` and its run has journaled `rows` rows:
/// the child and its run's id.
pub(crate) fn start_in(
    dir: &Scratch,
    cwd: &Path,
    args: &[&str],
    (first, rows): (&str, u64),
) -> (std::process::Child, String) {
    let (child, id, stdout) = spawned(dir, cwd, args);
    let line = stdout.recv_timeout(Duration::from_mins(1));
    assert_eq!(line.as_deref(), Ok(first), "the program runs");
    waits(dir, &id, rows);
    (child, id)
}

/// `hd ARGS` in `cwd`, started in its own process group: the child, its
/// run's id, and the lines of its standard output.
fn spawned(
    dir: &Scratch,
    cwd: &Path,
    args: &[&str],
) -> (std::process::Child, String, mpsc::Receiver<String>) {
    let mut child = hd(dir)
        .current_dir(cwd)
        .args(args)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run hd");
    let lines = |pipe: Box<dyn std::io::Read + Send>| {
        let (said, heard) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if said.send(line).is_err() {
                    break;
                }
            }
        });
        heard
    };
    let stderr = lines(Box::new(child.stderr.take().expect("standard error")));
    let stdout = lines(Box::new(child.stdout.take().expect("standard output")));
    let id = announced(&stderr.recv_timeout(Duration::from_mins(2)).expect("the id"));
    (child, id, stdout)
}

/// Returns once run `id` has journaled no row for `quiet`: a step
/// instance's rows depend on its polls, so no fixed count marks a
/// point between two of the program's own calls.
fn settled(dir: &Scratch, id: &str, quiet: Duration) {
    let rows = || {
        listed(dir)
            .iter()
            .find(|r| r["id"] == id)
            .and_then(|r| r["rows"].as_u64())
    };
    let mut last = rows();
    let mut since = std::time::Instant::now();
    while since.elapsed() < quiet {
        std::thread::sleep(Duration::from_millis(20));
        let now = rows();
        if now != last {
            (last, since) = (now, std::time::Instant::now());
        }
    }
}

/// Returns once run `id` has journaled `rows` rows. A stop then repeats
/// no call before them; a line's call, ended by its result row, is not
/// printed again.
fn waits(dir: &Scratch, id: &str, rows: u64) {
    let deadline = std::time::Instant::now() + Duration::from_mins(1);
    loop {
        let journaled = listed(dir)
            .iter()
            .find(|r| r["id"] == id)
            .and_then(|r| r["rows"].as_u64());
        if journaled.is_some_and(|journaled| journaled >= rows) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{journaled:?} rows");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `hd resume --list --format json` in `dir`: one `run` object per line.
pub(crate) fn listed(dir: &Scratch) -> Vec<serde_json::Value> {
    let list = run(dir, &["resume", "--list", "--format", "json"]);
    assert!(list.status.success(), "{}", text(&list.stderr));
    list.stdout
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).expect("a JSON line"))
        .collect()
}

/// Stops `child` as Ctrl-C does. SIGTERM ends `hd` as SIGINT does
/// (`cli.cancel.kill`), and a runner started in the background ignores
/// SIGINT, which its children inherit.
pub(crate) fn interrupt(mut child: std::process::Child) {
    let pid = Pid::from_raw(i32::try_from(child.id()).expect("hd pid"));
    kill(pid, Signal::SIGTERM).expect("send SIGTERM");
    let status = child.wait().expect("wait for hd");
    assert_eq!(status.signal(), Some(Signal::SIGTERM as i32), "{status:?}");
}

#[test]
fn ctrl_c_leaves_a_run_that_resumes_silently_with_its_own_status() {
    let dir = work("ctrl-c", CHARGE);
    let (child, id) = start(&dir, "charge");
    interrupt(child);
    let list = run(&dir, &["resume", "--list"]);
    let shown = text(&list.stdout);
    assert!(
        shown.starts_with(&id) && shown.contains("stopped"),
        "{shown}"
    );
    // The latest stopped run; `charge` is not printed again.
    let resumed = run(&dir, &["resume"]);
    assert_eq!(
        text(&resumed.stdout),
        "remind\n",
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(7));
    let rows = listed(&dir);
    assert_eq!(
        (&rows[0]["status"], &rows[0]["exit"]),
        (&"finished".into(), &7.into())
    );
    refused(&run(&dir, &["resume", &id]), "the run has finished");
    refused(&run(&dir, &["resume"]), "no stopped durable run");
}

#[test]
fn a_run_past_its_time_limit_resumes_with_a_new_one() {
    let dir = work("time-limit", CHARGE);
    let first = run(
        &dir,
        &[
            "--engine",
            "wasmtime",
            "--durable",
            "--time-limit",
            "300ms",
            "main.hd",
        ],
    );
    assert_eq!(first.status.code(), Some(3), "{}", text(&first.stderr));
    let id = announced(&text(&first.stderr));
    assert_eq!(text(&first.stdout), "charge\n");
    // The pinned limit stops it again; `--time-limit` gives it more
    // (`cli.resume.time-limit.replace`).
    let again = run(&dir, &["resume", &id]);
    assert_eq!(again.status.code(), Some(3), "{}", text(&again.stderr));
    let resumed = run(&dir, &["resume", &id, "--time-limit", "60s"]);
    assert_eq!(
        text(&resumed.stdout),
        "remind\n",
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(7));
}

#[test]
fn a_resume_keeps_the_program_arguments_directory_and_grants() {
    let dir = package("pinned", PINNED);
    std::fs::write(dir.join("src/note.txt"), "a note").expect("note.txt");
    std::fs::create_dir_all(dir.join("other")).expect("other");
    let src = dir.join("src");
    let open = ["run", "--engine", "wasmtime", "--durable", "--", "x", "y"];
    let (child, free) = start_in(&dir, &src, &open, ("ready", 3));
    interrupt(child);
    let only_other = format!("FsRead={}", dir.join("other").display());
    let narrow = [
        "run",
        "--engine",
        "wasmtime",
        "--durable",
        "--cap",
        &only_other,
        "--",
        "x",
        "y",
    ];
    let (child, kept) = start_in(&dir, &src, &narrow, ("ready", 3));
    interrupt(child);
    // An edit applies to new runs only.
    std::fs::write(dir.join("src/main.hd"), QUICK).expect("edit main.hd");
    // From the package root, where no `note.txt` is.
    let resumed = run(&dir, &["resume", &free]);
    assert_eq!(
        text(&resumed.stdout),
        "x y\na note\n",
        "{}",
        text(&resumed.stderr)
    );
    let resumed = run(&dir, &["resume", &kept]);
    assert_eq!(
        text(&resumed.stdout),
        "x y\ncannot read note.txt\n",
        "{}",
        text(&resumed.stderr)
    );
}

#[test]
fn a_failed_run_is_refused() {
    let dir = work("failed", FAILING);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    let id = announced(&text(&out.stderr));
    let list = text(&run(&dir, &["resume", "--list"]).stdout);
    assert!(list.contains("finished (panic: explicit-panic)"), "{list}");
    let rows = listed(&dir);
    assert_eq!(rows[0]["status"], "finished");
    assert_eq!(rows[0]["panic"], "explicit-panic");
    refused(&run(&dir, &["resume", &id]), "the run has finished");
}

#[test]
fn a_running_run_is_locked_and_a_cancelled_one_is_refused() {
    let dir = work("locked", WAITING);
    let (child, id) = start(&dir, "ready");
    let locked = run(&dir, &["resume", &id]);
    refused(&locked, &format!("process {}", child.id()));
    let list = text(&run(&dir, &["resume", "--list"]).stdout);
    assert!(
        list.contains(&format!("running (process {})", child.id())),
        "{list}"
    );
    let rows = listed(&dir);
    assert_eq!(rows[0]["status"], "running");
    assert_eq!(rows[0]["process"], child.id());
    refused(
        &run(&dir, &["resume", "--cancel", &id]),
        "running in process",
    );
    interrupt(child);
    let cancelled = run(&dir, &["resume", "--cancel", &id]);
    assert!(cancelled.status.success(), "{}", text(&cancelled.stderr));
    refused(&run(&dir, &["resume", &id]), "cancelled");
    refused(&run(&dir, &["resume", "--cancel", &id]), "cancelled");
    let rows = listed(&dir);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "run");
    assert_eq!(rows[0]["id"], id.as_str());
    assert_eq!(rows[0]["program"], "main.hd");
    assert_eq!(rows[0]["status"], "cancelled");
}

#[test]
fn a_damaged_or_foreign_run_is_refused() {
    let dir = work("damaged", CHARGE);
    let (child, id) = start(&dir, "charge");
    interrupt(child);
    let config = dir.join(".hd/runs").join(&id).join("run.json");
    let pinned = std::fs::read_to_string(&config).expect("run.json");
    // A journal format no hd serves.
    let foreign = pinned.replacen("\"journal\": 1", "\"journal\": 99", 1);
    assert_ne!(foreign, pinned, "{pinned}");
    std::fs::write(&config, &foreign).expect("write run.json");
    refused(&run(&dir, &["resume", &id]), &id);
    std::fs::write(&config, "{").expect("write run.json");
    refused(&run(&dir, &["resume", &id]), &id);
    refused(&run(&dir, &["resume", "0123"]), "no run id");
    refused(
        &run(&dir, &["resume", "0123456789abcdef0123456789abcdef"]),
        "no durable run has the id",
    );
    refused(&run(&dir, &["resume", &id, "--cap", "Console"]), "--cap");
    // A usage error is no refusal: status 101 (`cli.exit.hd-failure`).
    let usage = run(&dir, &["resume", "--list", &id]);
    assert_eq!(usage.status.code(), Some(101), "{}", text(&usage.stderr));
}

#[test]
fn a_package_run_keeps_its_runs_through_clean() {
    let dir = package("clean", QUICK);
    let first = hd(&dir)
        .current_dir(dir.join("src"))
        .args(["run", "--engine", "wasmtime", "--durable"])
        .output()
        .expect("run hd");
    assert!(first.status.success(), "{}", text(&first.stderr));
    assert_eq!(text(&first.stdout), "done\n");
    let id = announced(&text(&first.stderr));
    // The runs are the package's, wherever in it the run started.
    assert_eq!(ids(&dir), [id]);
    let clean = run(&dir, &["clean"]);
    assert!(clean.status.success(), "{}", text(&clean.stderr));
    assert_eq!(ids(&dir).len(), 1);
}

#[test]
fn an_ordinary_run_writes_no_run() {
    let dir = work("ordinary", QUICK);
    let out = run(&dir, &["--engine", "wasmtime", "main.hd"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(std::fs::symlink_metadata(dir.join(".hd")).is_err());
}

#[test]
fn a_durable_run_needs_wasmtime() {
    let dir = work("node", QUICK);
    let out = run(&dir, &["--engine", "node", "--durable", "main.hd"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("wasmtime"),
        "{}",
        text(&out.stderr)
    );
    assert!(ids(&dir).is_empty());
}

/// `cli.durable.step`, `cli.durable.step.host`: the step runs in its own
/// instance while a sibling task goes on, with the run's arguments, grant
/// and working directory, and prints to the run's standard output.
#[test]
fn a_step_runs_in_its_own_instance_beside_the_rest_of_the_program() {
    let dir = work("step-beside", STEP_BESIDE);
    std::fs::write(dir.join("note.txt"), "noted").expect("note.txt");
    let out = run(
        &dir,
        &[
            "--engine",
            "wasmtime",
            "--durable",
            "--cap",
            "FsRead=.",
            "main.hd",
            "--",
            "x",
            "y",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "sibling\nstep: x y, noted\nmain: 42\n");
}

/// `cli.durable.step.panic`: the step's report, with its frames, is the
/// run's panic at the step's call, and the run is finished.
#[test]
fn a_steps_panic_is_the_runs_panic() {
    let dir = work("step-panics", STEP_PANICS);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert_eq!(text(&out.stdout), "before\n");
    assert_eq!(
        stderr
            .matches("panic: explicit-panic: the card is gone\n")
            .count(),
        1,
        "reported once: {stderr}"
    );
    assert!(
        stderr.contains("main.hd:9 main.main"),
        "the step's frame: {stderr}"
    );
    let rows = listed(&dir);
    assert_eq!(
        (&rows[0]["status"], &rows[0]["panic"]),
        (&"finished".into(), &"explicit-panic".into())
    );
}

/// `cli.durable.step.end`, `cli.durable.finished`: a step that exhausts
/// its stack or its heap panics with that category. The step's attempt
/// ends with the panic, the run ends with it, and the run is finished.
#[test]
fn a_steps_stack_or_heap_exhaustion_is_its_end_and_the_runs() {
    for (name, program, category) in [
        ("step-stack", STEP_STACK, "stack-exhausted"),
        ("step-heap", STEP_HEAP, "heap-exhausted"),
    ] {
        let dir = work(name, program);
        let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{name}: {stderr}");
        assert_eq!(text(&out.stdout), "before\n", "{name}");
        assert_eq!(
            stderr.matches(&format!("panic: {category}: ")).count(),
            1,
            "{name}, reported once: {stderr}"
        );
        let rows = listed(&dir);
        assert_eq!(
            (&rows[0]["status"], &rows[0]["panic"]),
            (&"finished".into(), &category.into()),
            "{name}"
        );
        let id = announced(&stderr);
        let path = dir.join(".hd/runs").join(&id).join("journal");
        let journal = hd_run::durable::read(
            &std::fs::read(path).expect("journal"),
            hd_run::runs::parse_id(&id).expect("id"),
        )
        .expect("a whole journal");
        let ends: Vec<_> = journal
            .events()
            .iter()
            .filter_map(|event| match event {
                Event::StepEnd {
                    outcome: StepOutcome::Panic(p),
                    ..
                }
                | Event::End(End::Panic(p)) => Some(p.category.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ends, [category, category], "{name}: {:?}", journal.events());
    }
}

/// `cli.resume.step.again`: a step stopped while
/// it runs runs again, from its start, on a resume.
#[test]
fn a_step_stopped_while_it_runs_runs_again_on_a_resume() {
    let dir = work("step-slow", STEP_SLOW);
    // `before`'s call and result, then the step's start.
    let (child, id) = start(&dir, "before");
    interrupt(child);
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        text(&resumed.stdout),
        "step start\nstep end\nafter 40\n",
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(0));
}

/// `cli.resume.step.replay`: a finished step's value
/// is replayed on a resume, and the step does not run again.
#[test]
fn a_finished_step_is_replayed_on_a_resume() {
    let dir = work("step-done", STEP_DONE);
    // The step's three rows, `ready 40`'s two, then the wait's call.
    let (child, id) = start_in(
        &dir,
        &dir,
        &["--engine", "wasmtime", "--durable", "main.hd"],
        ("ready 40", 6),
    );
    interrupt(child);
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        text(&resumed.stdout),
        "after\n",
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(0));
}

/// `std-remote.steps.run.reference`: a remote reference a step returns
/// decodes onto a closed transport, so a call through it is
/// `CrossError.Unreachable`, live and replayed from the journal.
#[test]
fn a_reference_a_step_returns_is_unreachable_live_and_replayed() {
    let dir = work("step-reference", STEP_REFERENCE);
    // The step's three rows, `live ...`'s two, then the wait's call.
    let (child, id) = start_in(
        &dir,
        &dir,
        &["--engine", "wasmtime", "--durable", "main.hd"],
        ("live unreachable", 6),
    );
    interrupt(child);
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        text(&resumed.stdout),
        "after unreachable\n",
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(0));
}

/// The panic of a step that does not start: one `durable-unsupported`
/// report whose message starts with `message`; the run is finished.
/// Returns the report's line.
fn unsupported(name: &str, program: &str, message: &str) -> String {
    let dir = work(name, program);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert_eq!(text(&out.stdout), "before\n");
    let reports: Vec<&str> = (stderr.lines())
        .filter(|l| l.starts_with(&format!("panic: durable-unsupported: {message}")))
        .collect();
    assert_eq!(reports.len(), 1, "{stderr}");
    let rows = listed(&dir);
    assert_eq!(
        (&rows[0]["status"], &rows[0]["panic"]),
        (&"finished".into(), &"durable-unsupported".into())
    );
    reports[0].to_owned()
}

/// `std-durable.step-do.nested`: a step that starts another step panics
/// in its instance, and the outer step's call panics with it, so the run
/// is finished. Without `--durable` the inner step runs in place.
#[test]
fn a_nested_step_panics_and_ends_the_run() {
    let report = unsupported("step-nested", STEP_NESTED, "nested step `inner`");
    assert_eq!(report, "panic: durable-unsupported: nested step `inner`");
    let dir = work("step-nested-in-place", STEP_NESTED);
    let out = run(&dir, &["--engine", "wasmtime", "main.hd"]);
    assert_eq!(
        text(&out.stdout),
        "before\nafter 2\n",
        "{}",
        text(&out.stderr)
    );
}

/// `cli.resume.step.replay`, `cli.resume.step.again`: two steps under
/// `join!`, stopped with neither finished, with one finished, and with
/// both finished. The resume serves the recorded results in the order
/// they came (the log the branches keep prints it), runs an unfinished
/// step again, and the program's output across the stop is an
/// uninterrupted run's, but for the last line before the stop, which
/// may repeat (`docs/compiler/durable-runs.md`, "Guarantees").
#[test]
fn steps_under_join_resume_in_their_recorded_order_from_each_stop() {
    let whole = "start\nfast 1\nslow 2\njoined 3\norder fast,slow\n";
    let dir = work("step-join-whole", STEP_JOIN);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    assert_eq!(text(&out.stdout), whole, "{}", text(&out.stderr));
    // Each stop comes once the program printed these lines and its
    // journal is quiet: both steps running; the slow one running after
    // `fast 1`; the program sleeping after `joined 3`.
    for (stop, printed) in [
        ("neither", "start\n"),
        ("fast", "start\nfast 1\n"),
        ("both", "start\nfast 1\nslow 2\njoined 3\n"),
    ] {
        let dir = work(&format!("step-join-{stop}"), STEP_JOIN);
        let args = ["--engine", "wasmtime", "--durable", "main.hd"];
        let (child, id, stdout) = spawned(&dir, &dir, &args);
        for line in printed.lines() {
            let got = stdout.recv_timeout(Duration::from_mins(1));
            assert_eq!(got.as_deref(), Ok(line), "stopped with {stop} finished");
        }
        settled(&dir, &id, Duration::from_millis(300));
        interrupt(child);
        let resumed = run(&dir, &["resume", &id]);
        // Console output is not recorded, so a line printed after the
        // last recorded row, here before the join's wait, may repeat
        // once: only that line.
        let rest = text(&resumed.stdout);
        let last = printed.lines().last().map(|l| format!("{l}\n"));
        let rest = match last {
            Some(last) if format!("{printed}{rest}") != whole => {
                rest.strip_prefix(&last).unwrap_or(&rest).to_owned()
            }
            _ => rest,
        };
        assert_eq!(
            format!("{printed}{rest}"),
            whole,
            "stopped with {stop} finished: {}",
            text(&resumed.stderr)
        );
        assert_eq!(resumed.status.code(), Some(0), "stopped with {stop}");
    }
}

/// `std-durable.step-key`: a step's key is the run's id, its name and
/// the count of earlier steps of that name, and a step run again on a
/// resume keeps it. Outside a durable run's step there is none.
#[test]
fn a_steps_key_names_its_run_and_count_and_survives_a_resume() {
    let dir = work("step-key", STEP_KEY);
    // `outside`'s two rows, the first step's three, the second's start.
    let (child, id) = start_in(
        &dir,
        &dir,
        &["--engine", "wasmtime", "--durable", "main.hd"],
        ("outside false", 6),
    );
    interrupt(child);
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        text(&resumed.stdout),
        format!("{id}/charge/0\n{id}/charge/1\n"),
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(0));
    let dir = work("step-key-in-place", STEP_KEY);
    let out = run(&dir, &["--engine", "wasmtime", "main.hd"]);
    assert_eq!(text(&out.stdout), "outside false\nnone\nnone\n");
}

/// `annot.step.body`, `std-durable.step`: an `@step` function's every
/// call is a step named by its path. A finished one is replayed with its
/// recorded result, its body not run again; one stopped while it runs
/// runs again from its start, with its parameter.
#[test]
fn a_step_function_is_replayed_or_run_again_on_a_resume() {
    let dir = work("step-function", STEP_FUNCTION);
    // `charge!`'s rows and `charged`'s, then `confirm!`'s start and its
    // wait's call.
    let (child, id) = start_in(
        &dir,
        &dir,
        &["--engine", "wasmtime", "--durable", "main.hd"],
        ("charge ran", 9),
    );
    interrupt(child);
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        text(&resumed.stdout),
        format!("{id}/main.charge/0 1999 confirmed\n"),
        "{}",
        text(&resumed.stderr)
    );
    assert_eq!(resumed.status.code(), Some(0));
}

/// `std-remote.steps.run.named`: a run of two steps ends. Each step's
/// frame bytes move into its host leaf, which frees them once; a leaf
/// that freed bytes its caller freed too broke the second step (#3126).
#[test]
fn a_run_of_two_step_functions_ends() {
    let dir = work("step-function-ends", STEP_FUNCTION);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[..2], ["charge ran", "charged"], "{stdout}");
    assert!(
        lines.len() == 3 && lines[2].ends_with("/main.charge/0 1999 confirmed"),
        "{stdout}"
    );
}

/// `std-remote.steps.run.captures`: a step whose captures hold a remote
/// reference ends the run before it starts.
#[test]
fn a_step_that_captures_a_reference_ends_the_run() {
    let report = unsupported(
        "step-captures-reference",
        STEP_CAPTURES_REFERENCE,
        "a step's captures hold a remote reference",
    );
    assert!(report.ends_with("reference"), "{report}");
}

/// `std-remote.steps.run.providers`: a step under a `$.with` provider of
/// a key of its row ends the run before it starts, naming the trait.
#[test]
fn a_step_under_a_with_provider_ends_the_run() {
    let report = unsupported(
        "step-with-provider",
        STEP_WITH_PROVIDER,
        "a step cannot use its caller's provider of `",
    );
    assert!(report.ends_with(".main.Tag`"), "{report}");
}

/// `std-remote.steps.run.providers`: the run's own provider, installed
/// again by `$.with`, is no other provider, and the step runs.
#[test]
fn a_step_under_the_runs_own_provider_runs() {
    let dir = work("step-own-provider", STEP_OWN_PROVIDER);
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "slept\n");
}

/// `hd test --durable` (`cli.test.durable`) runs each step of a test case
/// in a step instance of its own, so each of the four differences from a
/// step in place fails a case that `hd test` passes: a `$.with`
/// provider, a global's change, a global the caller set, and a returned
/// remote reference. So does a nested step (`std-durable.step-do.nested`). Another engine is refused with status 101
/// (`cli.test.durable.engine`).
#[test]
fn hd_test_durable_catches_each_difference_of_a_step_instance() {
    let dir = work("test-durable", STEP_TESTS);
    let in_place = run(&dir, &["test", "--engine", "wasmtime", "main.hd"]);
    let shown = text(&in_place.stdout);
    assert!(
        in_place.status.success(),
        "{shown}{}",
        text(&in_place.stderr)
    );
    assert!(
        shown.contains("test result: ok. 5 passed; 0 failed"),
        "{shown}"
    );
    let durable = run(
        &dir,
        &["test", "--engine", "wasmtime", "--durable", "main.hd"],
    );
    let shown = text(&durable.stdout);
    assert_eq!(
        durable.status.code(),
        Some(1),
        "{shown}{}",
        text(&durable.stderr)
    );
    for line in [
        "panic: durable-unsupported: a step cannot use its caller's provider of `",
        "panic: assertion-failed: the caller sees the change: actual 0, expected 1",
        "panic: assertion-failed: the caller's value: actual 0, expected 5",
        "panic: assertion-failed: the worker lives: actual \"unreachable\", expected \"ok 2\"",
        "panic: durable-unsupported: nested step `inner`",
        "test result: FAILED. 0 passed; 5 failed",
    ] {
        assert!(shown.contains(line), "{line}: {shown}");
    }
    assert!(ids(dir.path()).is_empty(), "a test keeps no run");
    let node = run(&dir, &["test", "--engine", "node", "--durable", "main.hd"]);
    assert_eq!(node.status.code(), Some(101));
    assert!(
        text(&node.stderr).contains("add `--engine wasmtime`"),
        "{}",
        text(&node.stderr)
    );
}

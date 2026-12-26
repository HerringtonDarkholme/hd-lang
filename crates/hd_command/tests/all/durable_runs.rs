//! Durable runs for the test of a C provider in one (`c_providers.rs`): a run
//! that is held at a row of its journal, stopped, and refused. The tests of
//! durable runs are hd programs, `tests/command/tests/durable_runs.hd` and
//! `durable_faults.hd`; this goes with `c_providers.rs`.

use std::io::{BufRead as _, BufReader};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use hd_testkit::Scratch;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

fn hd(dir: &Scratch) -> Command {
    crate::hd_cmd(dir.path(), &dir.cache())
}

fn run(dir: &Scratch, args: &[&str]) -> Output {
    hd(dir).args(args).output().expect("run hd")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The one id `out`'s standard error announced.
fn announced(out: &str) -> String {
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
fn listed(dir: &Scratch) -> Vec<serde_json::Value> {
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

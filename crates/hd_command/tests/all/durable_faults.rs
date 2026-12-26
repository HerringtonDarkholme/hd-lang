//! Durable runs under storage faults (`cli.resume.*`, Refused Runs): a run
//! that a crash cut at a row resumes from that row, and a run whose kept
//! files are damaged, belong to another hd or another run, or no longer
//! match the program is refused, exit 1 with one diagnostic, and is left
//! as it was.
//!
//! No case waits on a clock. A finished run's journal is cut back to one
//! of its row boundaries, which is the journal a crash right after that
//! row reached storage leaves: the stopped run a signal or a host failure
//! leaves differs from it only in rows a resume never reads.

use std::path::PathBuf;

use hd_run::durable::{self, Event};
use hd_testkit::Scratch;
use serde_json::Value;

use crate::durable_runs::{announced, listed, refused, run, text, work};

/// Prints `one`, `two` and `three` with a clock read between each two,
/// then exits with status 5.
const TWO_LINES: &str = include_str!("../command/programs/durable_runs/two_lines.hd");

/// [`TWO_LINES`] whose first clock read is `monotonic`, not `now`: its
/// first call differs.
const TWO_LINES_OTHER: &str = include_str!("../command/programs/durable_runs/two_lines_other.hd");

/// Prints `start` and reads the clock, then adds past `i32`'s largest value and prints the
/// sum: a panic in a dev build, a wrapped sum in a release build.
const WRAPS: &str = include_str!("../command/programs/durable_runs/wraps.hd");

/// A finished durable run of `program` in a fresh directory `name`, with
/// the extra `hd` flags `flags`: the directory, the run's id and its
/// journal's bytes.
fn finished(name: &str, program: &str, flags: &[&str]) -> (Scratch, String, Vec<u8>) {
    let dir = work(name, program);
    let mut args = vec!["--engine", "wasmtime", "--durable"];
    args.extend(flags);
    args.push("main.hd");
    let out = run(&dir, &args);
    let id = announced(&text(&out.stderr));
    let bytes = std::fs::read(journal_path(&dir, &id)).expect("journal");
    (dir, id, bytes)
}

fn run_file(dir: &Scratch, id: &str, name: &str) -> PathBuf {
    dir.join(".hd/runs").join(id).join(name)
}

fn journal_path(dir: &Scratch, id: &str) -> PathBuf {
    run_file(dir, id, "journal")
}

fn run_id(id: &str) -> u128 {
    hd_run::runs::parse_id(id).expect("a run id")
}

/// The journal `bytes` of run `id`, decoded: each row's event and the
/// offset its row ends at. A row boundary is a prefix that decodes whole,
/// with no torn tail; the scan is quadratic in the journal's length,
/// which a test keeps to a few hundred bytes.
fn rows(bytes: &[u8], id: &str) -> Vec<(Event, usize)> {
    let id = run_id(id);
    let whole = durable::read(bytes, id).expect("a whole journal");
    let ends: Vec<usize> = (1..=bytes.len())
        .filter(|&len| {
            durable::read(&bytes[..len], id).is_ok_and(|j| j.torn() == 0 && j.valid_len() == len)
        })
        .collect();
    assert_eq!(ends.len(), whole.events().len(), "one end per row");
    whole.events().iter().cloned().zip(ends).collect()
}

/// Writes `bytes` as run `id`'s journal.
fn put_journal(dir: &Scratch, id: &str, bytes: &[u8]) {
    std::fs::write(journal_path(dir, id), bytes).expect("write the journal");
}

/// Run `id`'s `run.json`, as JSON.
fn config(dir: &Scratch, id: &str) -> Value {
    let text = std::fs::read(run_file(dir, id, "run.json")).expect("run.json");
    serde_json::from_slice(&text).expect("run.json parses")
}

fn put_config(dir: &Scratch, id: &str, value: &Value) {
    std::fs::write(run_file(dir, id, "run.json"), format!("{value:#}\n")).expect("write run.json");
}

/// The lines a resume of [`TWO_LINES`] cut after `kept` rows prints.
/// Output is no recorded call: a resume prints nothing until its replay
/// passes the last kept row (`cli.resume.replay`), so a line prints again
/// only when the program wrote it after the last call the record holds.
/// A call kept without its result is made again (`cli.resume.resend`).
fn printed_after(kept: &[(Event, usize)]) -> String {
    let calls = kept
        .iter()
        .filter(|(event, _)| matches!(event, Event::Intent { .. }))
        .count();
    ["one\n", "two\n", "three\n"][calls..].concat()
}

/// The row count up to and including the first call's result.
fn through_first_result(rows: &[(Event, usize)]) -> usize {
    1 + rows
        .iter()
        .position(|(event, _)| matches!(event, Event::Result { .. }))
        .expect("a result row")
}

/// The id and status `hd resume --list --format json` gives `id`.
fn status_of(dir: &Scratch, id: &str) -> Value {
    listed(dir)
        .into_iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} is listed"))
}

/// `cli.durable.stopped`, `cli.resume`, `cli.resume.replay`,
/// `cli.resume.resend`, `cli.resume.exit`: whatever row a crash cut the
/// journal after, the run is stopped, the latest stopped run, and a
/// resume prints only what the record has not answered, then exits with
/// the program's status. A torn row after the cut changes nothing.
#[test]
fn a_run_cut_after_any_row_resumes_from_that_row() {
    let (dir, id, whole) = finished("cut", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    assert!(matches!(rows.last(), Some((Event::End(_), _))), "{rows:?}");
    // Every boundary from the header to the row before `End`.
    for kept in 1..rows.len() {
        let end = rows[kept - 1].1;
        let next = rows[kept].1;
        for torn in [0, (next - end) / 2] {
            put_journal(&dir, &id, &whole[..end + torn]);
            assert_eq!(status_of(&dir, &id)["status"], "stopped", "{kept} rows");
            let resumed = run(&dir, &["resume"]);
            assert_eq!(
                (text(&resumed.stdout), resumed.status.code()),
                (printed_after(&rows[..kept]), Some(5)),
                "cut after {kept} rows, {torn} torn bytes: {}",
                text(&resumed.stderr)
            );
            let row = status_of(&dir, &id);
            assert_eq!(
                (&row["status"], &row["exit"]),
                (&"finished".into(), &5.into())
            );
        }
    }
}

/// `cli.resume.refused.damaged`, `cli.resume.list.detail`,
/// `cli.resume.cancel`: a damaged row with rows after it is no torn
/// tail. The resume is refused and changes nothing, the list shows the
/// run corrupt with its reason, and a cancel, which needs no replay,
/// still cancels it.
#[test]
fn a_run_with_a_damaged_row_is_refused_unchanged_and_can_be_cancelled() {
    let (dir, id, whole) = finished("corrupt", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    let kept = through_first_result(&rows);
    let mut damaged = whole[..rows[kept - 1].1].to_vec();
    // A byte inside the first call's intent row, the second row.
    damaged[rows[0].1 + 2] ^= 0x40;
    put_journal(&dir, &id, &damaged);
    refused(&run(&dir, &["resume", &id]), &id);
    assert_eq!(
        std::fs::read(journal_path(&dir, &id)).expect("journal"),
        damaged
    );
    let row = status_of(&dir, &id);
    assert_eq!(row["status"], "corrupt", "{row}");
    assert!(
        row["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "{row}"
    );
    // The latest stopped run is no corrupt one.
    refused(&run(&dir, &["resume"]), "no stopped durable run");
    let cancelled = run(&dir, &["resume", "--cancel", &id]);
    assert!(cancelled.status.success(), "{}", text(&cancelled.stderr));
    assert_eq!(status_of(&dir, &id)["status"], "cancelled");
}

/// `cli.resume.refused.identity`, `cli.resume.providers`,
/// `cli.resume.cancel`: a run that needs another host ABI, or a provider
/// this hd does not select, is refused by name and listed incompatible.
/// A cancel still cancels it, since it runs nothing.
#[test]
fn a_run_another_hd_needs_is_refused_by_what_it_needs_and_can_be_cancelled() {
    let (dir, id, whole) = finished("identity", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    put_journal(&dir, &id, &whole[..rows[through_first_result(&rows) - 1].1]);
    let pinned = config(&dir, &id);
    for (field, value, says) in [
        ("abi", Value::from(99), "host ABI 99"),
        (
            "providers",
            Value::from(vec!["acme.ledger@2"]),
            "acme.ledger@2",
        ),
    ] {
        let mut other = pinned.clone();
        other[field] = value;
        put_config(&dir, &id, &other);
        refused(&run(&dir, &["resume", &id]), says);
        assert_eq!(config(&dir, &id), other, "{field}: run.json is unchanged");
        if field == "abi" {
            let row = status_of(&dir, &id);
            assert_eq!(row["status"], "incompatible", "{row}");
            assert!(
                row["reason"].as_str().is_some_and(|r| r.contains(says)),
                "{row}"
            );
        }
    }
    // An incompatible run is cancelled with its fields kept.
    let cancelled = run(&dir, &["resume", "--cancel", &id]);
    assert!(cancelled.status.success(), "{}", text(&cancelled.stderr));
    assert_eq!(status_of(&dir, &id)["status"], "cancelled");
    assert_eq!(
        config(&dir, &id)["providers"],
        Value::from(vec!["acme.ledger@2"])
    );
}

/// `cli.resume.refused.damaged`: a run whose journal is another run's,
/// or whose `program.wasm` is not the module `run.json` pins, is refused
/// and left as it was.
#[test]
fn a_run_with_another_runs_journal_or_program_is_refused() {
    let (dir, id, whole) = finished("foreign", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    let cut = rows[through_first_result(&rows) - 1].1;
    // A second run of the same program in the same directory.
    let out = run(&dir, &["--engine", "wasmtime", "--durable", "main.hd"]);
    let other = announced(&text(&out.stderr));
    let theirs = std::fs::read(journal_path(&dir, &other)).expect("journal");
    let their_rows = durable::read(&theirs, run_id(&other)).expect("their journal");
    let their_cut = rows_end(&theirs, &other, their_rows.events().len() - 1);
    put_journal(&dir, &id, &theirs[..their_cut]);
    refused(&run(&dir, &["resume", &id]), &id);
    assert_eq!(status_of(&dir, &id)["status"], "corrupt");
    // Its own journal again, with another program's bytes.
    put_journal(&dir, &id, &whole[..cut]);
    let program = run_file(&dir, &id, "program.wasm");
    let pinned = std::fs::read(&program).expect("program.wasm");
    let mut changed = pinned.clone();
    changed.extend_from_slice(b"\0");
    std::fs::write(&program, &changed).expect("write program.wasm");
    refused(&run(&dir, &["resume", &id]), "not the program");
    assert_eq!(std::fs::read(&program).expect("program.wasm"), changed);
    std::fs::write(&program, &pinned).expect("write program.wasm");
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        (text(&resumed.stdout), resumed.status.code()),
        ("two\nthree\n".to_owned(), Some(5)),
        "{}",
        text(&resumed.stderr)
    );
}

/// The offset run `id`'s journal `bytes` ends its first `kept` rows at.
fn rows_end(bytes: &[u8], id: &str, kept: usize) -> usize {
    rows(bytes, id)[kept - 1].1
}

/// `cli.resume.diverged`: a program that makes another call than the
/// record at a row is refused there, with status 1, and the record is
/// kept. The program here is another module pinned under the run's hash,
/// as a program whose calls depend on something the record does not
/// hold would be.
#[test]
fn a_resume_that_diverges_from_the_record_is_refused_and_keeps_it() {
    let (dir, id, whole) = finished("diverged", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    let cut = &whole[..rows[through_first_result(&rows) - 1].1];
    put_journal(&dir, &id, cut);
    let bytes = other_program();
    std::fs::write(run_file(&dir, &id, "program.wasm"), &bytes).expect("program.wasm");
    let mut pinned = config(&dir, &id);
    pinned["program_hash"] = hd_run::runs::id_text(hd_base::hash128(&bytes).0).into();
    put_config(&dir, &id, &pinned);
    let out = run(&dir, &["resume", &id]);
    refused(&out, &format!("durable run {id}: diverged at row 1: "));
    assert_eq!(text(&out.stdout), "", "nothing replayed prints");
    assert_eq!(
        std::fs::read(journal_path(&dir, &id)).expect("journal"),
        cut,
        "the record is unchanged"
    );
    assert_eq!(status_of(&dir, &id)["status"], "stopped");
    // In machine output the refusal is one diagnostic too, on standard
    // error with the other diagnostics of `hd resume`.
    let json = run(&dir, &["resume", &id, "--format", "json"]);
    assert_eq!(json.status.code(), Some(1), "{}", text(&json.stderr));
    assert_eq!(text(&json.stdout), "");
    let lines: Vec<Value> = json
        .stderr
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).expect("only JSON lines"))
        .collect();
    let diagnostics: Vec<&Value> = lines.iter().filter(|l| l["kind"] == "diagnostic").collect();
    assert_eq!(diagnostics.len(), 1, "{lines:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert!(
        diagnostics[0]["message"]
            .as_str()
            .is_some_and(|m| m.contains("diverged at row 1: ")),
        "{lines:?}"
    );
}

/// The pinned program of a finished durable run of [`TWO_LINES_OTHER`].
fn other_program() -> Vec<u8> {
    let (dir, id, _) = finished("other-program", TWO_LINES_OTHER, &[]);
    std::fs::read(run_file(&dir, &id, "program.wasm")).expect("program.wasm")
}

/// `cli.resume.pinned`, Refused Runs: a run kept by another hd that reads
/// its journal format and serves its ABI resumes, whatever else that hd
/// wrote in `run.json`, and the source's edits since apply to new runs
/// only.
#[test]
fn a_run_from_a_compatible_hd_resumes_its_pinned_program() {
    let (dir, id, whole) = finished("compatible", TWO_LINES, &[]);
    let rows = rows(&whole, &id);
    put_journal(&dir, &id, &whole[..rows[through_first_result(&rows) - 1].1]);
    let mut pinned = config(&dir, &id);
    pinned["written_by"] = "hd 9.9.9".into();
    pinned["notes"] = serde_json::json!({ "upgrade": true });
    put_config(&dir, &id, &pinned);
    std::fs::write(dir.join("main.hd"), TWO_LINES_OTHER).expect("edit main.hd");
    let resumed = run(&dir, &["resume", &id]);
    assert_eq!(
        (text(&resumed.stdout), resumed.status.code()),
        ("two\nthree\n".to_owned(), Some(5)),
        "{}",
        text(&resumed.stderr)
    );
}

/// `cli.resume.pinned`: a run keeps the build profile it started with. A
/// release run resumes as release code, whose sum wraps, and a dev run as
/// dev code, whose sum panics, whichever profile a new run would take.
#[test]
fn a_run_resumes_with_the_build_profile_it_started_with() {
    for (name, flags, stdout, status) in [
        ("release", &["--release"][..], "-2147483596\n", Some(0)),
        ("dev", &[][..], "", Some(3)),
    ] {
        let (dir, id, whole) = finished(&format!("profile-{name}"), WRAPS, flags);
        let rows = rows(&whole, &id);
        put_journal(&dir, &id, &whole[..rows[through_first_result(&rows) - 1].1]);
        let resumed = run(&dir, &["resume", &id]);
        let stderr = text(&resumed.stderr);
        assert_eq!(
            (text(&resumed.stdout).as_str(), resumed.status.code()),
            (stdout, status),
            "{name}: {stderr}"
        );
        assert_eq!(
            stderr.contains("panic: integer-overflow"),
            name == "dev",
            "{name}: {stderr}"
        );
    }
}

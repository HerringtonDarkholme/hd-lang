//! A durable run's resume (`selfhost/src/durable/replay.hd`): a run that crashes at any
//! journal append resumes from its journal, replaying every row with its
//! output muted, and goes on live. The tests of `hd` itself crash whole runs at
//! each row (`crates/hd_command/tests/command/tests/durable_faults.hd`); these
//! need the embedder's cancel, its clock or its syncs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hd_driver::{BuildProfile, Goal, OptLevel, Packages};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::internals::Shared;
use hd_run_wasmtime::{EngineConfig, HostIo, RunOptions};
use hd_stages::durable::{Kind, Row};

use super::journaled::{Journal, Run, ended, of, replaying};

mod power_loss;
mod time;

pub(crate) fn build(source: &str) -> Vec<u8> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = hd_driver::build_packages(
        &host,
        "app",
        &Packages {
            target: hd_base::EngineTarget::Wasmtime,
            level: OptLevel::Dev,
            checked: true,
            build_profile: BuildProfile::Checked,
            ..Default::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    out.wasm.expect("a program")
}

/// What one run printed, and how it ended: the outcome, or the error
/// the run returned.
struct Ran {
    end: Result<Outcome, String>,
    out: String,
    err: String,
}

/// Runs `wasm` as an ordinary run, with no engine: what it printed.
fn run_plain(wasm: &[u8]) -> String {
    let (out, err) = (Shared::default(), Shared::default());
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
    };
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits::default(),
        args: vec![],
        program: "ordinary".into(),
    };
    let end = hd_run_wasmtime::run_wasm(
        EngineConfig::default(),
        wasm,
        &setup,
        io,
        &RunOptions::default(),
    );
    assert!(end.is_ok(), "{}", String::from_utf8_lossy(&err.take()));
    String::from_utf8(out.take()).unwrap()
}

fn run(wasm: &[u8], run: Run) -> (Ran, Journal) {
    run_with(wasm, run, None)
}

/// [`run`], under the embedder's cancel, asked as `cancel` says ([`run_in`]).
fn run_with(wasm: &[u8], run: Run, cancel: Option<usize>) -> (Ran, Journal) {
    let (ran, journal, _) = run_in(wasm, run, cancel, None);
    (ran, journal)
}

/// [`run_with`], with the time limit `wall_ms`, and whether the engine
/// still replays at the end. With `cancel` the embedder can cancel, and does
/// once so many calls of the live run waited: how long the program takes to
/// compile and start does not decide where.
fn run_in(
    wasm: &[u8],
    run: Run,
    cancel: Option<usize>,
    wall_ms: Option<u64>,
) -> (Ran, Journal, bool) {
    let engine = Arc::clone(&run.engine);
    let (out, err) = (Shared::default(), Shared::default());
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
    };
    let setup = HostSetup {
        grants: Grants::default(),
        limits: Limits {
            wall_ms,
            ..Limits::default()
        },
        args: vec![],
        program: "durable".into(),
    };
    let interrupt = hd_run_wasmtime::HostInterrupt::new();
    let options = RunOptions {
        engine: Some(&engine),
        cancel: cancel.map(|_| (&interrupt, std::time::Duration::from_secs(10))),
        ..RunOptions::default()
    };
    let ended = AtomicBool::new(false);
    let end = std::thread::scope(|s| {
        if let Some(calls) = cancel.filter(|&calls| calls < usize::MAX) {
            let (engine, interrupt, ended) = (&engine, &interrupt, &ended);
            let made = run.waits();
            s.spawn(move || {
                while !ended.load(Ordering::Relaxed) {
                    if !replaying(engine) && made() >= calls {
                        return interrupt.request();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            });
        }
        let end = hd_run_wasmtime::run_wasm(EngineConfig::default(), wasm, &setup, io, &options);
        ended.store(true, Ordering::Relaxed);
        end
    });
    let ran = Ran {
        end,
        out: String::from_utf8(out.take()).unwrap(),
        err: String::from_utf8(err.take()).unwrap(),
    };
    let replaying = replaying(&engine);
    drop(engine);
    (ran, run.over(), replaying)
}

/// A fresh run whose journal crashes at append `left` (the header is
/// append 0), tearing that append with `torn`.
fn fresh(left: usize, torn: bool) -> Run {
    Run::fresh(left, torn)
}

/// Resumes `journal`: what the resume read, its run, and what that wrote.
fn resume(wasm: &[u8], journal: &Journal) -> (Vec<Row>, Ran, Journal) {
    resume_with(wasm, journal, None)
}

/// [`resume`], under the embedder's cancel, asked as `cancel` says
/// ([`run_in`]).
fn resume_with(wasm: &[u8], journal: &Journal, cancel: Option<usize>) -> (Vec<Row>, Ran, Journal) {
    // No downtime: the run goes on at once.
    let run = journal.resume(std::time::Duration::ZERO);
    let (ran, after) = run_with(wasm, run, cancel);
    (journal.rows(), ran, after)
}

/// The import of `row`'s operation.
fn import(row: &Row) -> String {
    format!("{} {}", row.module, row.name)
}

/// How each op of `rows` ended, by its import: "result" or "abort",
/// sorted, since two runs may complete concurrent calls in either order.
fn settled(rows: &[Row]) -> Vec<String> {
    let results = of(rows, Kind::Result).map(|row| format!("{} result", import(row)));
    let aborts = of(rows, Kind::Abort).map(|row| format!("{} abort", import(row)));
    let mut ends: Vec<String> = results.chain(aborts).collect();
    hd_base::SliceSort::sort_stable(&mut ends[..]);
    ends
}

/// `journal` as a crash at its row `k` leaves it: with the rows before that
/// one, and half of it when `torn`. Cutting one run's journal, rather than
/// crashing a run of its own at each append, keeps the cuts on that journal's
/// rows however a rerun orders or batches concurrent completions.
fn crashed(journal: &Journal, rows: &[Row], k: usize, torn: bool) -> Journal {
    let end = |k: usize| usize::try_from(rows[k].end).unwrap();
    journal.cut(if torn {
        usize::midpoint(end(k - 1), end(k))
    } else {
        end(k - 1)
    })
}

/// The calls of `cancelled.hd` that waited once it is in its long sleep.
const IN_LONG_SLEEP: usize = 2;

/// `run`, whose cancel comes once the long sleep's `Pending` row is written,
/// again while the cancel arrived in the few instructions between that row and
/// the wait: a request that finds Wasm running stops the run and cancels nothing
/// (`hd_run_wasmtime`'s `cancel.rs`).
fn cancelled_in_the_wait<T>(run: impl Fn() -> T, ran: impl Fn(&T) -> &Ran) -> T {
    let mut result = run();
    for _ in 0..10 {
        if ran(&result).err != "stopped\n" {
            break;
        }
        result = run();
    }
    result
}

#[test]
fn a_crash_after_the_hosts_cancel_resumes_into_the_same_cleanup() {
    let wasm = build(include_str!("resume/cancelled.hd"));
    let (whole, journal) = cancelled_in_the_wait(
        || run_with(&wasm, fresh(usize::MAX, false), Some(IN_LONG_SLEEP)),
        |(ran, _)| ran,
    );
    assert_eq!(whole.end, Ok(Outcome::Cancelled), "{}", whole.err);
    assert_eq!(whole.out, "");
    let uninterrupted = journal.rows();
    let cancel = Some(Kind::Cancel);
    let cancel_row = uninterrupted.iter().position(|row| row.kind == cancel);
    let cancel_row = cancel_row.expect("the cancel's row");
    for k in 1..uninterrupted.len() {
        for torn in [false, true] {
            // A journal with the `Cancel` row replays
            // the cancel, and the resume hears no other. One without it
            // never cancelled: the embedder asks again, while the run
            // waits in its long sleep.
            let again = if k <= cancel_row {
                IN_LONG_SLEEP
            } else {
                usize::MAX
            };
            let cut = crashed(&journal, &uninterrupted, k, torn);
            let (kept, second, after) =
                cancelled_in_the_wait(|| resume_with(&wasm, &cut, Some(again)), |(_, ran, _)| ran);
            assert_eq!(kept.len(), k, "row {k}");
            assert_eq!(
                second.end,
                Ok(Outcome::Cancelled),
                "row {k}: {}",
                second.err
            );
            assert_eq!(second.out, "", "row {k}");
            let resumed = after.rows();
            assert!(ended(&resumed), "row {k}");
            assert_eq!(resumed[..k], uninterrupted[..k], "row {k}");
            // One cancel, and each op ends once, by its result or abort.
            let cancels = of(&resumed, Kind::Cancel).count();
            assert_eq!(cancels, 1, "row {k}, torn {torn}: {resumed:?}");
            let ops: Vec<u64> = of(&resumed, Kind::Result)
                .chain(of(&resumed, Kind::Abort))
                .map(|row| row.op)
                .collect();
            let ended: hd_base::HashSet<u64> = ops.iter().copied().collect();
            assert_eq!(ended.len(), ops.len(), "row {k}: an op ends twice");
            assert_eq!(ops.len(), of(&resumed, Kind::Intent).count(), "row {k}");
            // With the `Cancel` row, the same cleanup: the long sleep
            // aborted, the guard's sleep finished.
            if k > cancel_row {
                assert_eq!(settled(&resumed), settled(&uninterrupted), "row {k}");
            }
        }
    }
}

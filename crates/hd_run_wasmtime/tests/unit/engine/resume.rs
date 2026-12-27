//! A durable run's resume (`selfhost/src/durable/replay.hd`): a run that crashes at any
//! journal append resumes from its journal, replaying every row with its
//! output muted, and goes on live. Together the two runs print what an
//! uninterrupted run prints, and no completed call runs again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hd_driver::{BuildProfile, Goal, OptLevel, Packages};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::internals::Shared;
use hd_run_wasmtime::{EngineConfig, HostIo, RunOptions};
use hd_stages::durable::{Kind, Row};

use super::journaled::{Journal, Run, ended, is, of, replaying};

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
    /// The divergence the engine kept, which the embedder reports.
    diverged: Option<String>,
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
        diverged: engine.lock().unwrap().diverged().map(str::to_owned),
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

/// The import of each op a result completed, in the order of `rows`.
fn completed(rows: &[Row]) -> Vec<String> {
    of(rows, Kind::Result).map(import).collect()
}

/// The design's order, with a fake charge: each line stands for a
/// call that must not repeat once it completed.
const ORDER: &str = include_str!("resume/order.hd");

#[test]
fn a_crash_at_any_append_resumes_to_the_uninterrupted_output() {
    let wasm = build(ORDER);
    let (whole, journal) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "charge\nremind\norder 42 done\n");
    let uninterrupted = journal.rows();
    let rows = uninterrupted.len();
    let lines: Vec<&str> = whole.out.lines().collect();
    let after_row: Vec<usize> = std::iter::once(0)
        .chain((0..rows).filter(|&row| uninterrupted[row].kind == Some(Kind::Result)))
        .collect();
    assert_eq!(after_row.len(), lines.len());
    for k in 1..rows {
        for torn in [false, true] {
            let (first, cut) = run(&wasm, fresh(k, torn));
            assert!(
                !matches!(first.end, Ok(Outcome::Exit(0))),
                "append {k}: {}",
                first.err
            );
            let (kept, second, after) = resume(&wasm, &cut);
            assert_eq!(kept.len(), k, "append {k}");
            let whole_rows = usize::try_from(kept[k - 1].end).unwrap();
            assert_eq!(cut.bytes.len() > whole_rows, torn, "append {k}");
            assert_eq!(
                second.end,
                Ok(Outcome::Exit(0)),
                "append {k}: {}",
                second.err
            );
            // Output is not journaled: the replay mutes the program's
            // lines up to the journal's last row, and prints the rest.
            // Line `i` follows the `i`th result (the sleep before it).
            let last = k - 1;
            let shown: String = lines
                .iter()
                .zip(&after_row)
                .filter(|(_, row)| last <= **row)
                .flat_map(|(line, _)| [*line, "\n"])
                .collect();
            assert_eq!(second.out, shown, "append {k}");
            assert!(whole.out.starts_with(&first.out), "append {k}");
            // The resume keeps every row it read, and ends the run with
            // one result per op, as the uninterrupted run: a call sent
            // again keeps its op.
            let resumed = after.rows();
            assert!(ended(&resumed), "append {k}");
            assert_eq!(resumed[..k], kept[..], "append {k}");
            assert_eq!(completed(&resumed), completed(&uninterrupted), "append {k}");
        }
    }
}

/// The journal of a run of `wasm` cut after its first sleep's result.
fn after_the_first_sleep(wasm: &[u8]) -> Journal {
    let (whole, journal) = run(wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    let rows = journal.rows();
    let slept = of(&rows, Kind::Result).find(|row| is(row, "hd:Clock", "sleep.start"));
    journal.cut(usize::try_from(slept.unwrap().end).unwrap())
}

#[test]
fn a_resume_whose_program_asks_otherwise_stops_at_that_row() {
    let cut = after_the_first_sleep(&build(ORDER));
    let edited = build(&ORDER.replace("ms(30)", "ms(31)"));
    let (kept, ran, after) = resume(&edited, &cut);
    assert_eq!(ran.end, Ok(Outcome::Diverged), "{}", ran.err);
    assert_eq!(kept[1].kind, Some(Kind::Intent));
    assert!(is(&kept[1], "hd:Clock", "sleep.start"));
    let request = &kept[1].bytes;
    let hex = |bytes: &[u8]| {
        bytes.iter().fold(String::new(), |mut out, b| {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
            out
        })
    };
    let mut asked = Vec::new();
    hd_run::journal::put_int_arg(&mut asked, 31_000_000);
    let differ = asked.iter().zip(request).position(|(a, b)| a != b).unwrap();
    assert_eq!(
        ran.diverged,
        Some(format!(
            "diverged at row 1: the program called `hd:Clock` `sleep.start` with {} bytes 0x{}, \
             but the journal has a call of `hd:Clock` `sleep.start` with {} bytes 0x{}; the \
             requests first differ at byte {differ}",
            asked.len(),
            hex(&asked),
            request.len(),
            hex(request),
        ))
    );
    // The engine keeps the message for the embedder's refusal; the run
    // writes none of its own.
    assert_eq!(ran.err, "");
    // The replay muted the line before the call, and the journal keeps
    // its rows: no row follows a divergence, so it resumes again.
    assert_eq!(ran.out, "");
    assert_eq!(after.bytes, cut.bytes);
}

#[test]
fn a_resume_whose_program_ends_before_its_journal_stops_there() {
    let cut = after_the_first_sleep(&build(ORDER));
    let short = build(include_str!("resume/short.hd"));
    let (_, ran, after) = resume(&short, &cut);
    assert_eq!(ran.end, Ok(Outcome::Diverged), "{}", ran.err);
    assert_eq!(
        ran.diverged.as_deref(),
        Some(
            "diverged at row 1: the program ended with status 0, but the journal has a call of \
             `hd:Clock` `sleep.start`"
        )
    );
    assert_eq!((ran.out.as_str(), ran.err.as_str()), ("", ""));
    assert_eq!(after.bytes, cut.bytes);
}

/// `ORDER` with its charge and reminder appended to a ledger file at
/// `PATH`: an append in flight at the crash is settled by the file
/// check, not sent again.
const LEDGER: &str = include_str!("resume/ledger.hd");

#[test]
fn a_crash_at_any_append_charges_the_ledger_once() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().join("ledger");
    let path = ledger.to_str().unwrap().replace('\\', "/");
    let wasm = build(&LEDGER.replace("PATH", &path));
    let (whole, journal) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(
        std::fs::read_to_string(&ledger).unwrap(),
        "charge\nremind\n"
    );
    let rows = journal.rows().len();
    for k in 1..rows {
        for torn in [false, true] {
            std::fs::remove_file(&ledger).unwrap();
            let (first, cut) = run(&wasm, fresh(k, torn));
            assert!(
                !matches!(first.end, Ok(Outcome::Exit(0))),
                "append {k}: {}",
                first.err
            );
            let (_, second, _) = resume(&wasm, &cut);
            assert_eq!(
                second.end,
                Ok(Outcome::Exit(0)),
                "append {k}: {}",
                second.err
            );
            assert_eq!(
                std::fs::read_to_string(&ledger).unwrap(),
                "charge\nremind\n",
                "append {k}"
            );
            assert_eq!(second.out, "order 42 done\n", "append {k}");
        }
    }
}

/// Runs `wasm` whole, then resumes it from after its sleep: what each
/// printed.
fn whole_and_resumed(wasm: &[u8]) -> (String, String) {
    let (whole, _) = run(wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    let cut = after_the_first_sleep(wasm);
    let (_, resumed, _) = resume(wasm, &cut);
    assert_eq!(resumed.end, Ok(Outcome::Exit(0)), "{}", resumed.err);
    (whole.out, resumed.out)
}

#[test]
fn a_file_open_across_the_crash_reads_closed_after_the_resume() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str, bytes: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().replace('\\', "/")
    };
    let source = include_str!("resume/lost-file.hd")
        .replace("FIRST", &path("first", "abcd"))
        .replace("SECOND", &path("second", "wxyz"));
    let (whole, resumed) = whole_and_resumed(&build(&source));
    // A file opened and closed before the crash, then one held across it.
    assert_eq!(
        whole,
        "Result.Ok([119, 120])\nResult.Ok([97, 98])\nResult.Ok([99, 100])\nResult.Ok([119, 120])\n"
    );
    assert_eq!(
        resumed,
        "Result.Err(IoError.Closed)\nResult.Ok([119, 120])\n"
    );
}

#[test]
fn a_socket_open_across_the_crash_reads_closed_after_the_resume() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Each connection gets its bytes and stays open until the test ends.
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for mut stream in listener.incoming().flatten() {
            std::io::Write::write_all(&mut stream, b"okok").unwrap();
            held.push(stream);
        }
    });
    let source = include_str!("resume/lost-socket.hd").replace("PORT", &port.to_string());
    let (whole, resumed) = whole_and_resumed(&build(&source));
    assert_eq!(whole, "Result.Ok([111, 107])\nResult.Ok([111, 107])\n");
    assert_eq!(resumed, "Result.Err(NetError.Closed)\n");
}

#[cfg(unix)]
#[test]
fn a_child_running_across_the_crash_is_lost_after_the_resume() {
    let (whole, resumed) = whole_and_resumed(&build(include_str!("resume/lost-child.hd")));
    assert_eq!(whole, "exited 0\n");
    assert_eq!(
        resumed,
        "the durable run stopped while the child ran; the child is lost\n"
    );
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

#[test]
fn a_crash_among_overlapping_calls_and_an_abort_resumes_each_once() {
    let wasm = build(include_str!("resume/overlap.hd"));
    let (whole, journal) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "a b fast\n");
    let uninterrupted = journal.rows();
    // Four sleeps, two pending at once; the slow one aborted.
    assert_eq!(
        settled(&uninterrupted)
            .iter()
            .filter(|s| s.ends_with("abort"))
            .count(),
        1
    );
    // Whether `a` and `b` complete in two wakes or one, in this run or
    // in a resume, every check below holds: the cuts are this journal's
    // own rows, and the checks compare no order of completions.
    for k in 1..uninterrupted.len() {
        for torn in [false, true] {
            // The last row, `End`, is never kept.
            let cut = crashed(&journal, &uninterrupted, k, torn);
            let (kept, second, after) = resume(&wasm, &cut);
            assert_eq!(kept.len(), k, "append {k}");
            assert_eq!(
                second.end,
                Ok(Outcome::Exit(0)),
                "append {k}: {}",
                second.err
            );
            // The line comes after every row, so the resume prints it.
            assert_eq!(second.out, "a b fast\n", "append {k}");
            let resumed = after.rows();
            assert!(ended(&resumed), "append {k}");
            assert_eq!(resumed[..k], kept[..], "append {k}");
            // Each op ends once, by its result or its abort: nothing that
            // completed or was aborted runs again.
            assert_eq!(settled(&resumed), settled(&uninterrupted), "append {k}");
            // A wake names only handles the journal had pending.
            let mut pending: hd_base::HashSet<u32> = hd_base::HashSet::default();
            for row in &resumed {
                match row.kind {
                    Some(Kind::Pending) => pending.extend(&row.handles),
                    Some(Kind::Wake) => {
                        let named = row.handles.iter().all(|h| pending.contains(h));
                        assert!(named, "append {k}: {row:?}");
                    }
                    _ => {}
                }
            }
        }
    }
}

/// A fake payment server on loopback: it answers each request `200 OK`
/// and counts the POSTs to `/charge/N` by `N`. Its port and its counts.
fn charge_server() -> (u16, Arc<Mutex<Vec<usize>>>) {
    use std::io::{BufRead as _, Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let charges = Arc::new(Mutex::new(vec![0; 3]));
    let counted = Arc::clone(&charges);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream);
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            if let Some(n) = head
                .strip_prefix("POST /charge/")
                .and_then(|rest| rest.split(' ').next())
                .and_then(|n| n.parse::<usize>().ok())
            {
                counted.lock().unwrap()[n] += 1;
            }
            let _ = reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        }
    });
    (port, charges)
}

/// The counts of `charges` since the last call, which it resets.
fn taken(charges: &Mutex<Vec<usize>>) -> Vec<usize> {
    std::mem::replace(&mut *charges.lock().unwrap(), vec![0; 3])
}

/// The charges whose POST has its result in `rows`: an `hd:Http`
/// `send.start` intent whose request names `/charge/N`, then its result.
fn charged(rows: &[Row]) -> Vec<usize> {
    of(rows, Kind::Result)
        .filter(|row| is(row, "hd:Http", "send.start"))
        .filter_map(|row| {
            let request = &rows[usize::try_from(row.op).unwrap()].bytes;
            (0..3).find(|n| {
                let path = format!("/charge/{n}");
                request.windows(path.len()).any(|w| w == path.as_bytes())
            })
        })
        .collect()
}

/// The design's first tier-1 test: completed sequential HTTP calls are
/// not sent again, and the one in flight at the crash is. Cut after every
/// row of one run's journal, torn or not, a resume sends each charge
/// whose result the kept rows lack exactly once, and no other.
#[test]
fn a_crash_at_any_row_sends_each_charge_without_a_result_once() {
    let (port, charges) = charge_server();
    let wasm = build(&include_str!("resume/charges.hd").replace("PORT", &port.to_string()));
    let (whole, journal) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "charged 0\ncharged 1\ncharged 2\ndone\n");
    assert_eq!(taken(&charges), [1, 1, 1]);
    let uninterrupted = journal.rows();
    assert_eq!(charged(&uninterrupted), [0, 1, 2]);
    for k in 1..uninterrupted.len() {
        for torn in [false, true] {
            let cut = crashed(&journal, &uninterrupted, k, torn);
            let (kept, second, after) = resume(&wasm, &cut);
            assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
            assert!(second.out.ends_with("done\n"), "row {k}: {}", second.out);
            let kept = charged(&kept);
            let sent: Vec<usize> = (0..3).map(|n| usize::from(!kept.contains(&n))).collect();
            assert_eq!(taken(&charges), sent, "row {k}");
            let resumed = after.rows();
            assert!(ended(&resumed), "row {k}");
            assert_eq!(charged(&resumed), [0, 1, 2], "row {k}");
        }
    }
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

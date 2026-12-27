//! Tier 1's resume (`hd_run::durable` replay): a run that crashes at any
//! journal append resumes from its journal, replaying every row with its
//! output muted, and goes on live. Together the two runs print what an
//! uninterrupted run prints, and no completed call runs again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hd_driver::{BuildProfile, Goal, OptLevel, Packages};
use hd_run::durable::{self, Engine as _, Event, Journal, Sink, Tier1, Writer};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::internals::Shared;
use hd_run_wasmtime::{EngineConfig, HostIo, RunOptions, Wrapped};

mod time;

const RUN: u128 = 11;

mod power_loss;

/// A journal file that a crash cuts off: appends past `left` fail, and
/// with `torn` the failing one leaves half its frame behind.
#[derive(Debug)]
struct Disk {
    bytes: Vec<u8>,
    left: usize,
    torn: bool,
}

impl Sink for Disk {
    fn append(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if self.left == 0 {
            if std::mem::take(&mut self.torn) {
                self.bytes.extend_from_slice(&bytes[..bytes.len() / 2]);
            }
            return Err(std::io::Error::other("crashed"));
        }
        self.left -= 1;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> std::io::Result<()> {
        // What a power-loss test sees of the storage order.
        hd_run_wasmtime::internals::fs::mark(self.bytes.len());
        Ok(())
    }
}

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

fn run(wasm: &[u8], engine: Tier1<Disk>) -> (Ran, Vec<u8>) {
    run_with(wasm, engine, None)
}

/// [`run`], under the embedder's cancel, asked as `cancel` says ([`run_in`]).
fn run_with(wasm: &[u8], engine: Tier1<Disk>, cancel: Option<usize>) -> (Ran, Vec<u8>) {
    let (ran, bytes, _) = run_in(wasm, engine, cancel, None);
    (ran, bytes)
}

/// [`run_with`], with the time limit `wall_ms`, and whether the engine
/// still replays at the end. With `cancel` the embedder can cancel, and does
/// once the live run has made that many calls: how long the program takes to
/// compile and start does not decide where.
fn run_in(
    wasm: &[u8],
    engine: Tier1<Disk>,
    cancel: Option<usize>,
    wall_ms: Option<u64>,
) -> (Ran, Vec<u8>, bool) {
    let engine = Arc::new(Mutex::new(engine));
    let wrapped: Wrapped = engine.clone();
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
        engine: Some(&wrapped),
        cancel: cancel.map(|_| (&interrupt, std::time::Duration::from_secs(10))),
        ..RunOptions::default()
    };
    let ended = AtomicBool::new(false);
    let end = std::thread::scope(|s| {
        if let Some(calls) = cancel.filter(|&calls| calls < usize::MAX) {
            let (engine, interrupt, ended) = (&engine, &interrupt, &ended);
            s.spawn(move || {
                while !ended.load(Ordering::Relaxed) {
                    if made(&engine.lock().unwrap()) >= calls {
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
    let (bytes, replaying, diverged) = {
        let engine = engine.lock().unwrap();
        (
            engine.journal().sink().bytes.clone(),
            engine.replaying(),
            engine.diverged().map(str::to_owned),
        )
    };
    let ran = Ran {
        end,
        out: String::from_utf8(out.take()).unwrap(),
        err: String::from_utf8(err.take()).unwrap(),
        diverged,
    };
    (ran, bytes, replaying)
}

/// The calls that the live run `engine` has made; none while it replays.
fn made(engine: &Tier1<Disk>) -> usize {
    if engine.replaying() {
        return 0;
    }
    let bytes = &engine.journal().sink().bytes;
    let journal = durable::read(bytes, RUN).expect("a journal");
    (journal.events().iter())
        .filter(|e| matches!(e, Event::Intent { .. }))
        .count()
}

/// A fresh run whose journal crashes at append `left` (the header is
/// append 0), tearing that append with `torn`.
fn fresh(left: usize, torn: bool) -> Tier1<Disk> {
    let disk = Disk {
        bytes: Vec::new(),
        left,
        torn,
    };
    Tier1::new(Writer::create(disk, RUN).unwrap())
}

/// Resumes the journal `bytes`: what the resume read, and its run.
fn resume(wasm: &[u8], bytes: &[u8]) -> (Journal, Ran, Vec<u8>) {
    resume_with(wasm, bytes, None)
}

/// [`resume`], under the embedder's cancel, asked as `cancel` says
/// ([`run_in`]).
fn resume_with(wasm: &[u8], bytes: &[u8], cancel: Option<usize>) -> (Journal, Ran, Vec<u8>) {
    let journal = durable::read(bytes, RUN).expect("a journal");
    let disk = Disk {
        bytes: bytes[..journal.valid_len()].to_vec(),
        left: usize::MAX,
        torn: false,
    };
    let writer = Writer::resume(disk, RUN, &journal).expect("a writer");
    // No downtime: the run started now.
    let engine = Tier1::resume(&journal, writer, std::time::SystemTime::now()).expect("an engine");
    let (ran, bytes) = run_with(wasm, engine, cancel);
    (journal, ran, bytes)
}

/// The import of each op a result completed, in `journal`'s order.
fn completed(journal: &Journal) -> Vec<String> {
    let name = |op| match journal.event(op) {
        Some(Event::Intent { import, .. }) => {
            let (m, n) = journal.import(*import).unwrap();
            format!("{m} {n}")
        }
        other => panic!("op {op:?} is {other:?}"),
    };
    journal
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Result { op, .. } => Some(name(*op)),
            _ => None,
        })
        .collect()
}

/// The design's order, with a fake charge: each line stands for a
/// call that must not repeat once it completed.
const ORDER: &str = include_str!("resume/order.hd");

#[test]
fn a_crash_at_any_append_resumes_to_the_uninterrupted_output() {
    let wasm = build(ORDER);
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "charge\nremind\norder 42 done\n");
    let uninterrupted = durable::read(&bytes, RUN).unwrap();
    let rows = uninterrupted.events().len();
    let lines: Vec<&str> = whole.out.lines().collect();
    let after_row: Vec<usize> = std::iter::once(0)
        .chain(
            uninterrupted
                .events()
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(e, Event::Result { .. }))
                .map(|(row, _)| row),
        )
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
            let (journal, second, after) = resume(&wasm, &cut);
            assert_eq!(journal.events().len(), k, "append {k}");
            assert_eq!(journal.torn() > 0, torn, "append {k}");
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
            let resumed = durable::read(&after, RUN).unwrap();
            assert!(resumed.ended(), "append {k}");
            assert_eq!(resumed.events()[..k], journal.events()[..], "append {k}");
            assert_eq!(completed(&resumed), completed(&uninterrupted), "append {k}");
        }
    }
}

/// The journal of a run of `wasm` cut after its first sleep's result.
fn after_the_first_sleep(wasm: &[u8]) -> Vec<u8> {
    let (whole, bytes) = run(wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    let rows = durable::read(&bytes, RUN).unwrap();
    let sleep = |op| match rows.event(op) {
        Some(Event::Intent { import, .. }) => {
            rows.import(*import) == Some(("hd:Clock", "sleep.start"))
        }
        _ => false,
    };
    let k = rows
        .events()
        .iter()
        .position(|e| matches!(e, Event::Result { op, .. } if sleep(*op)))
        .unwrap()
        + 1;
    let (_, cut) = run(wasm, fresh(k, false));
    cut
}

#[test]
fn a_resume_whose_program_asks_otherwise_stops_at_that_row() {
    let cut = after_the_first_sleep(&build(ORDER));
    let edited = build(&ORDER.replace("ms(30)", "ms(31)"));
    let (journal, ran, after) = resume(&edited, &cut);
    assert_eq!(ran.end, Ok(Outcome::Diverged), "{}", ran.err);
    let ((m, n), request) = match &journal.events()[1] {
        Event::Intent {
            import, request, ..
        } => (journal.import(*import).unwrap(), request),
        other => panic!("{other:?}"),
    };
    assert_eq!((m, n), ("hd:Clock", "sleep.start"));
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
    assert_eq!(after, cut);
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
    assert_eq!(after, cut);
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
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(
        std::fs::read_to_string(&ledger).unwrap(),
        "charge\nremind\n"
    );
    let rows = durable::read(&bytes, RUN).unwrap().events().len();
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

/// How each op of `journal` ended, by its import: "result" or "abort",
/// sorted, since two runs may complete concurrent calls in either order.
fn settled(journal: &Journal) -> Vec<String> {
    let name = |op| match journal.event(op) {
        Some(Event::Intent { import, .. }) => {
            let (m, n) = journal.import(*import).unwrap();
            format!("{m} {n}")
        }
        other => panic!("op {op:?} is {other:?}"),
    };
    let mut ends: Vec<String> = journal
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Result { op, .. } => Some(format!("{} result", name(*op))),
            Event::Abort { op } => Some(format!("{} abort", name(*op))),
            _ => None,
        })
        .collect();
    hd_base::SliceSort::sort_stable(&mut ends[..]);
    ends
}

/// Where each row of the journal `bytes` ends: a cut at `ends[k - 1]`
/// keeps rows `..k`, as a crash at that append would. Cutting one run's
/// journal, rather than crashing a run of its own at each append, keeps
/// the cuts on that journal's rows however a rerun orders or batches
/// concurrent completions, and every cut before the `End` row.
fn row_ends(bytes: &[u8]) -> Vec<usize> {
    (1..=bytes.len())
        .filter_map(|n| durable::read(&bytes[..n], RUN).ok())
        .filter(|j| !j.events().is_empty())
        .map(|j| j.valid_len())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[test]
fn a_crash_among_overlapping_calls_and_an_abort_resumes_each_once() {
    let wasm = build(include_str!("resume/overlap.hd"));
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "a b fast\n");
    let uninterrupted = durable::read(&bytes, RUN).unwrap();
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
    let ends = row_ends(&bytes);
    assert_eq!(ends.len(), uninterrupted.events().len());
    for k in 1..ends.len() {
        for torn in [false, true] {
            // The crash cuts the journal after row `k - 1`, tearing row
            // `k` with `torn`; the last row, `End`, is never kept.
            let end = if torn {
                usize::midpoint(ends[k - 1], ends[k])
            } else {
                ends[k - 1]
            };
            let (journal, second, after) = resume(&wasm, &bytes[..end]);
            assert_eq!(journal.events().len(), k, "append {k}");
            assert_eq!(
                second.end,
                Ok(Outcome::Exit(0)),
                "append {k}: {}",
                second.err
            );
            // The line comes after every row, so the resume prints it.
            assert_eq!(second.out, "a b fast\n", "append {k}");
            let resumed = durable::read(&after, RUN).unwrap();
            assert!(resumed.ended(), "append {k}");
            assert_eq!(resumed.events()[..k], journal.events()[..], "append {k}");
            // Each op ends once, by its result or its abort: nothing that
            // completed or was aborted runs again.
            assert_eq!(settled(&resumed), settled(&uninterrupted), "append {k}");
            // A wake names only handles the journal had pending.
            let mut pending = hd_base::HashSet::default();
            for e in resumed.events() {
                match e {
                    Event::Pending { handle, .. } => {
                        pending.insert(*handle);
                    }
                    Event::Wake { handles, .. } => {
                        assert!(
                            handles.iter().all(|h| pending.contains(h)),
                            "append {k}: {e:?}"
                        );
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

/// The charges whose POST has its result in `journal`: an `hd:Http`
/// `send.start` intent whose request names `/charge/N`, then its result.
fn charged(journal: &Journal) -> Vec<usize> {
    journal
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Result { op, .. } => match journal.event(*op) {
                Some(Event::Intent {
                    import, request, ..
                }) if journal.import(*import) == Some(("hd:Http", "send.start")) => {
                    (0..3).find(|n| {
                        let path = format!("/charge/{n}");
                        request.windows(path.len()).any(|w| w == path.as_bytes())
                    })
                }
                _ => None,
            },
            _ => None,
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
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "charged 0\ncharged 1\ncharged 2\ndone\n");
    assert_eq!(taken(&charges), [1, 1, 1]);
    let uninterrupted = durable::read(&bytes, RUN).unwrap();
    assert_eq!(charged(&uninterrupted), [0, 1, 2]);
    let ends = row_ends(&bytes);
    assert_eq!(ends.len(), uninterrupted.events().len());
    for k in 1..ends.len() {
        for torn in [false, true] {
            let end = if torn {
                usize::midpoint(ends[k - 1], ends[k])
            } else {
                ends[k - 1]
            };
            let (journal, second, after) = resume(&wasm, &bytes[..end]);
            assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
            assert!(second.out.ends_with("done\n"), "row {k}: {}", second.out);
            let kept = charged(&journal);
            let sent: Vec<usize> = (0..3).map(|n| usize::from(!kept.contains(&n))).collect();
            assert_eq!(taken(&charges), sent, "row {k}");
            let resumed = durable::read(&after, RUN).unwrap();
            assert!(resumed.ended(), "row {k}");
            assert_eq!(charged(&resumed), [0, 1, 2], "row {k}");
        }
    }
}

/// The calls `cancelled.hd` has made once it waits in its long sleep.
const IN_LONG_SLEEP: usize = 2;

/// `run`, whose cancel comes once the long sleep's row is written, again
/// while the cancel arrived in the few instructions between that row and the
/// wait: a request that finds Wasm running stops the run and cancels nothing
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
    let (whole, bytes) = cancelled_in_the_wait(
        || run_with(&wasm, fresh(usize::MAX, false), Some(IN_LONG_SLEEP)),
        |(ran, _)| ran,
    );
    assert_eq!(whole.end, Ok(Outcome::Cancelled), "{}", whole.err);
    assert_eq!(whole.out, "");
    let uninterrupted = durable::read(&bytes, RUN).unwrap();
    assert!(
        uninterrupted
            .events()
            .iter()
            .any(|e| matches!(e, Event::Cancel { .. })),
        "{:?}",
        uninterrupted.events()
    );
    let ends = row_ends(&bytes);
    assert_eq!(ends.len(), uninterrupted.events().len());
    let cancel_row = uninterrupted
        .events()
        .iter()
        .position(|e| matches!(e, Event::Cancel { .. }))
        .unwrap();
    for k in 1..ends.len() {
        for torn in [false, true] {
            // The crash cuts the journal after row `k - 1`, tearing row
            // `k` with `torn`. A journal with the `Cancel` row replays
            // the cancel, and the resume hears no other. One without it
            // never cancelled: the embedder asks again, while the run
            // waits in its long sleep.
            let end = if torn {
                usize::midpoint(ends[k - 1], ends[k])
            } else {
                ends[k - 1]
            };
            let again = if k <= cancel_row {
                IN_LONG_SLEEP
            } else {
                usize::MAX
            };
            let (journal, second, after) = cancelled_in_the_wait(
                || resume_with(&wasm, &bytes[..end], Some(again)),
                |(_, ran, _)| ran,
            );
            assert_eq!(journal.events().len(), k, "row {k}");
            assert_eq!(
                second.end,
                Ok(Outcome::Cancelled),
                "row {k}: {}",
                second.err
            );
            assert_eq!(second.out, "", "row {k}");
            let resumed = durable::read(&after, RUN).unwrap();
            assert!(resumed.ended(), "row {k}");
            assert_eq!(
                resumed.events()[..k],
                uninterrupted.events()[..k],
                "row {k}"
            );
            // One cancel, and each op ends once, by its result or abort.
            let events = resumed.events();
            let count = |f: &dyn Fn(&Event) -> bool| events.iter().filter(|e| f(e)).count();
            assert_eq!(count(&|e| matches!(e, Event::Cancel { .. })), 1, "row {k}");
            let mut ended = hd_base::HashSet::default();
            for e in events {
                if let Event::Result { op, .. } | Event::Abort { op } = e {
                    assert!(ended.insert(*op), "row {k}: {op:?} ends twice");
                }
            }
            assert_eq!(
                ended.len(),
                count(&|e| matches!(e, Event::Intent { .. })),
                "row {k}"
            );
            // With the `Cancel` row, the same cleanup: the long sleep
            // aborted, the guard's sleep finished.
            if k > cancel_row {
                assert_eq!(settled(&resumed), settled(&uninterrupted), "row {k}");
            }
        }
    }
}

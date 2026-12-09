//! Tier 1's resume (`hd_run::durable` replay): a run that crashes at any
//! journal append resumes from its journal, replaying every row with its
//! output muted, and goes on live. Together the two runs print what an
//! uninterrupted run prints, and no completed call runs again.

use std::sync::{Arc, Mutex};

use hd_driver::{BuildProfile, Goal, OptLevel, Packages};
use hd_run::durable::{self, Event, Journal, Sink, Tier1, Writer};
use hd_run::{Grants, HostSetup, Limits, Outcome};
use hd_run_wasmtime::internals::Shared;
use hd_run_wasmtime::{EngineConfig, HostIo, RunOptions, Wrapped};

const RUN: u128 = 11;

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
        Ok(())
    }
}

pub(crate) fn build(source: &str) -> Vec<u8> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", source);
    let store = hd_cache::MemoryStore::default();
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

fn run(wasm: &[u8], engine: Tier1<Disk>) -> (Ran, Vec<u8>) {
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
        limits: Limits::default(),
        args: vec![],
        program: "durable".into(),
    };
    let options = RunOptions {
        engine: Some(&wrapped),
        ..RunOptions::default()
    };
    let end = hd_run_wasmtime::run_wasm(EngineConfig::default(), wasm, &setup, io, &options)
        .map(|(outcome, _)| outcome);
    let bytes = engine.lock().unwrap().journal().sink().bytes.clone();
    let ran = Ran {
        end,
        out: String::from_utf8(out.take()).unwrap(),
        err: String::from_utf8(err.take()).unwrap(),
    };
    (ran, bytes)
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
    let journal = durable::read(bytes, RUN).expect("a journal");
    let disk = Disk {
        bytes: bytes[..journal.valid_len()].to_vec(),
        left: usize::MAX,
        torn: false,
    };
    let writer = Writer::resume(disk, RUN, &journal).expect("a writer");
    let engine = Tier1::resume(&journal, writer).expect("an engine");
    let (ran, bytes) = run(wasm, engine);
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

/// The journal of `ORDER` cut after its first sleep's result.
fn after_the_first_sleep(wasm: &[u8]) -> Vec<u8> {
    let (_, bytes) = run(wasm, fresh(usize::MAX, false));
    let rows = durable::read(&bytes, RUN).unwrap();
    let k = rows
        .events()
        .iter()
        .position(|e| matches!(e, Event::Result { .. }))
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
    assert_eq!(ran.end, Ok(Outcome::Exit(1)), "{}", ran.err);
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
        ran.err,
        format!(
            "diverged at row 1: the program called `hd:Clock` `sleep.start` with {} bytes 0x{}, \
             but the journal has a call of `hd:Clock` `sleep.start` with {} bytes 0x{}; the \
             requests first differ at byte {differ}\n",
            asked.len(),
            hex(&asked),
            request.len(),
            hex(request),
        )
    );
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
    assert_eq!(ran.end, Ok(Outcome::Exit(1)), "{}", ran.err);
    assert_eq!(
        ran.err,
        "diverged at row 1: the program ended with status 0, but the journal has a call of \
         `hd:Clock` `sleep.start`\n"
    );
    assert_eq!(ran.out, "");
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

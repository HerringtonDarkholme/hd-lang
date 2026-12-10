//! Durable time through the host: a resumed run's `monotonic()` goes on
//! from the run's start, counting the time it was stopped, and its time
//! limit counts only what runs past the replay. The engine's own tests
//! move a test clock; these check the host serves what it computes
//! (`cli.resume.time.monotonic`, `cli.resume.time-limit.live`).

use std::time::{Duration, SystemTime};

use super::{Disk, RUN, Ran, build, fresh, run, run_in};
use hd_run::Outcome;
use hd_run::durable::{self, Event, Journal, Tier1, Writer};

const HOUR: Duration = Duration::from_secs(3600);

/// Resumes the journal `bytes` of a run that started at `origin`, under
/// the time limit `wall_ms`: the run, and whether it still replayed at
/// its end.
fn resume_at(wasm: &[u8], bytes: &[u8], origin: SystemTime, wall_ms: Option<u64>) -> (Ran, bool) {
    let journal = durable::read(bytes, RUN).expect("a journal");
    let disk = Disk {
        bytes: bytes[..journal.valid_len()].to_vec(),
        left: usize::MAX,
        torn: false,
    };
    let writer = Writer::resume(disk, RUN, &journal).expect("a writer");
    let engine = Tier1::resume(&journal, writer, origin).expect("an engine");
    let (ran, _, replaying) = run_in(wasm, engine, None, wall_ms);
    (ran, replaying)
}

/// The `monotonic` readings `journal` records.
fn readings(journal: &Journal) -> usize {
    journal
        .events()
        .iter()
        .filter(|e| {
            let Event::Result { op, .. } = e else {
                return false;
            };
            let Some(Event::Intent { import, .. }) = journal.event(*op) else {
                return false;
            };
            journal
                .import(*import)
                .is_some_and(|(_, name)| name == "monotonic")
        })
        .count()
}

#[test]
fn a_resumed_runs_monotonic_time_counts_the_hour_it_was_stopped() {
    let wasm = build(include_str!("monotonic.hd"));
    let (whole, bytes) = run(&wasm, fresh(usize::MAX, false));
    assert_eq!(whole.end, Ok(Outcome::Exit(0)), "{}", whole.err);
    assert_eq!(whole.out, "0 0\ntrue\n");
    let rows = durable::read(&bytes, RUN).unwrap().events().len();
    for k in 1..rows {
        // The run's start, as `hd` takes it before the engine's.
        let start = SystemTime::now();
        let (_, cut) = run(&wasm, fresh(k, false));
        let recorded = readings(&durable::read(&cut, RUN).unwrap());
        // The run is resumed as if it started an hour earlier, so it was
        // stopped for an hour: the hour falls between the last recorded
        // reading and the first live one.
        let (second, _) = resume_at(&wasm, &cut, start - HOUR, None);
        assert_eq!(second.end, Ok(Outcome::Exit(0)), "row {k}: {}", second.err);
        let hours = match recorded {
            1 => "1 0",
            2 => "0 1",
            _ => "0 0",
        };
        assert_eq!(second.out, format!("{hours}\ntrue\n"), "row {k}");
    }
}

#[test]
fn a_resumes_time_limit_counts_from_the_end_of_its_replay() {
    let wasm = build(include_str!("monotonic.hd"));
    let (_, cut) = run(&wasm, fresh(7, false));
    // A limit already spent when the replay starts: the replay still
    // ends, and the limit stops the first live work.
    let (second, replaying) = resume_at(&wasm, &cut, SystemTime::now(), Some(0));
    assert!(!replaying, "the replay ended: {}", second.err);
    assert_eq!(second.end, Ok(Outcome::Exit(3)), "{}", second.err);
    assert!(second.err.contains("panic: time-limit"), "{}", second.err);
}

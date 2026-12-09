use std::io;

use super::{
    CHECKED, Corrupt, End, Event, Journal, Op, Panic, Scope, Sink, StepOutcome, Unfinished, Writer,
    read,
};

const RUN: u128 = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210;

/// A disk under fault injection: the bytes written, how many of them a
/// sync made durable, and the append or sync that fails.
#[derive(Debug, Default)]
struct Disk {
    bytes: Vec<u8>,
    durable: usize,
    /// The length of each append, in order.
    appends: Vec<usize>,
    fault: Option<Fault>,
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    /// Append number `n` writes `kept` of its bytes, then fails.
    Write { n: usize, kept: usize },
    /// Sync after append number `n` fails; the bytes stay written.
    Sync { n: usize },
}

impl Sink for Disk {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let n = self.appends.len();
        self.appends.push(bytes.len());
        if let Some(Fault::Write { n: at, kept }) = self.fault
            && at == n
        {
            self.bytes
                .extend_from_slice(&bytes[..kept.min(bytes.len())]);
            return Err(io::Error::other("injected write failure"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        if let Some(Fault::Sync { n }) = self.fault
            && n + 1 == self.appends.len()
        {
            return Err(io::Error::other("injected sync failure"));
        }
        self.durable = self.bytes.len();
        Ok(())
    }
}

fn panic(category: &str, message: &str) -> Panic {
    Panic {
        category: category.into(),
        message: message.into(),
    }
}

/// Writes one of every row and payload, with each op the calls return:
/// a request and a reply over 8 bytes, probes and none, an inline
/// completion, two overlapping calls that finish in the other order, a
/// cancellation, an abort, a step that fails once and returns, a step
/// that panics, and the run's end.
fn every_row(disk: Disk) -> Writer<Disk> {
    let mut w = Writer::create(disk, RUN).unwrap();
    let now = w
        .intent(0, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    w.result(now, &[1, 2, 3]).unwrap();
    let big: Vec<u8> = (0..=255).collect();
    let append = w
        .intent(
            1,
            ("hd:FsWrite", "append_text"),
            Scope::Main,
            &big,
            Some(b"inode 7, length 12"),
        )
        .unwrap();
    let sleep = w
        .intent(
            2,
            ("hd:Clock", "sleep.start"),
            Scope::Main,
            &[9],
            Some(&1_000_000_u64.to_le_bytes()),
        )
        .unwrap();
    // The append's reply is delivered after the sleep started.
    w.result(append, &big[..9]).unwrap();
    w.result(sleep, &[1, 4]).unwrap();
    // The same import again through its site, then through a new site.
    let again = w
        .intent(0, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    w.result(again, &[]).unwrap();
    let other = w
        .intent(7, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    w.wake(Scope::Main, 3, &[4, 9]).unwrap();
    w.abort(other).unwrap();
    w.cancel(Scope::Main, 4).unwrap();
    let step = w.step_begin("fetch", b"captures").unwrap();
    let inner = Scope::Step { step, attempt: 0 };
    w.intent(3, ("hd:Http", "send.start"), inner, b"GET /", None)
        .unwrap();
    w.wake(inner, 1, &[2]).unwrap();
    w.step_retry(step, 1, b"captures").unwrap();
    let retry = Scope::Step { step, attempt: 1 };
    let sent = w
        .intent(3, ("hd:Http", "send.start"), retry, b"GET /", None)
        .unwrap();
    w.result(sent, b"200").unwrap();
    w.cancel(retry, 2).unwrap();
    w.step_end(step, 1, &StepOutcome::Returned(big.clone()))
        .unwrap();
    let failing = w.step_begin("charge", &[]).unwrap();
    w.step_end(
        failing,
        0,
        &StepOutcome::Panic(panic("explicit-panic", "no")),
    )
    .unwrap();
    // A start pending on handle 11, then aborted.
    let held = w
        .intent(2, ("hd:Clock", "sleep.start"), Scope::Main, &[5], None)
        .unwrap();
    w.pending(held, 11).unwrap();
    w.abort(held).unwrap();
    w.end(&End::Panic(panic("heap-exhausted", "full"))).unwrap();
    w
}

fn every_row_events() -> Vec<Event> {
    let big: Vec<u8> = (0..=255).collect();
    let intent = |scope, import, request: &[u8], probes: Option<&[u8]>| Event::Intent {
        scope,
        import,
        request: request.to_vec(),
        probes: probes.map(<[u8]>::to_vec),
    };
    let result = |op, reply: &[u8]| Event::Result {
        op: Op(op),
        reply: reply.to_vec(),
    };
    let first = Scope::Step {
        step: Op(13),
        attempt: 0,
    };
    let retry = Scope::Step {
        step: Op(13),
        attempt: 1,
    };
    vec![
        Event::Header {
            format: super::FORMAT,
            run: RUN,
        },
        intent(Scope::Main, 0, &[], None),
        result(1, &[1, 2, 3]),
        intent(Scope::Main, 1, &big, Some(b"inode 7, length 12")),
        intent(Scope::Main, 2, &[9], Some(&1_000_000_u64.to_le_bytes())),
        result(3, &big[..9]),
        result(4, &[1, 4]),
        intent(Scope::Main, 0, &[], None),
        result(7, &[]),
        intent(Scope::Main, 0, &[], None),
        Event::Wake {
            scope: Scope::Main,
            poll: 3,
            handles: vec![4, 9],
        },
        Event::Abort { op: Op(9) },
        Event::Cancel {
            scope: Scope::Main,
            poll: 4,
        },
        Event::StepBegin {
            step: Op(13),
            attempt: 0,
            name: Some("fetch".into()),
            captures: b"captures".to_vec(),
        },
        intent(first, 3, b"GET /", None),
        Event::Wake {
            scope: first,
            poll: 1,
            handles: vec![2],
        },
        Event::StepBegin {
            step: Op(13),
            attempt: 1,
            name: None,
            captures: b"captures".to_vec(),
        },
        intent(retry, 3, b"GET /", None),
        result(17, b"200"),
        Event::Cancel {
            scope: retry,
            poll: 2,
        },
        Event::StepEnd {
            step: Op(13),
            attempt: 1,
            outcome: StepOutcome::Returned(big.clone()),
        },
        Event::StepBegin {
            step: Op(21),
            attempt: 0,
            name: Some("charge".into()),
            captures: vec![],
        },
        Event::StepEnd {
            step: Op(21),
            attempt: 0,
            outcome: StepOutcome::Panic(panic("explicit-panic", "no")),
        },
        intent(Scope::Main, 2, &[5], None),
        Event::Pending {
            op: Op(23),
            handle: 11,
        },
        Event::Abort { op: Op(23) },
        Event::End(End::Panic(panic("heap-exhausted", "full"))),
    ]
}

fn every_row_bytes() -> Vec<u8> {
    every_row(Disk::default()).sink().bytes.clone()
}

/// The byte offset where each row of [`every_row`] ends.
fn row_ends() -> Vec<usize> {
    let w = every_row(Disk::default());
    w.sink()
        .appends
        .iter()
        .scan(0, |at, len| {
            *at += len;
            Some(*at)
        })
        .collect()
}

#[test]
fn every_row_and_payload_round_trips() {
    let bytes = every_row_bytes();
    let journal = read(&bytes, RUN).unwrap();
    assert_eq!(journal.events(), every_row_events());
    assert_eq!(journal.valid_len(), bytes.len());
    assert_eq!(journal.torn(), 0);
    assert!(journal.ended());
    assert_eq!(journal.import(0), Some(("hd:Clock", "now")));
    assert_eq!(journal.import(1), Some(("hd:FsWrite", "append_text")));
    assert_eq!(journal.import(2), Some(("hd:Clock", "sleep.start")));
    assert_eq!(journal.import(3), Some(("hd:Http", "send.start")));
    assert_eq!(journal.import(4), None);
    assert_eq!(
        journal.event(Op(13)),
        Some(&every_row_events()[13]),
        "an op names the row that started it"
    );
    assert_eq!(journal.handle_end(), 12);
    assert_eq!(journal.pending_handle(Op(23)), None, "aborted");
    // Every operation is settled: answered, aborted or an ended step.
    // The first attempt's call is the step's, which reruns as a whole.
    assert_eq!(journal.unfinished().count(), 0);
}

#[test]
fn unfinished_lists_main_intents_and_steps_without_an_end() {
    let mut w = Writer::create(Disk::default(), RUN).unwrap();
    let a = w
        .intent(0, ("hd:Http", "send.start"), Scope::Main, b"A", None)
        .unwrap();
    let b = w
        .intent(0, ("hd:Http", "send.start"), Scope::Main, b"B", None)
        .unwrap();
    w.result(a, b"done").unwrap();
    let step = w.step_begin("turn", &[]).unwrap();
    w.intent(
        1,
        ("hd:Clock", "now"),
        Scope::Step { step, attempt: 0 },
        &[],
        None,
    )
    .unwrap();
    let journal = read(&w.sink().bytes, RUN).unwrap();
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(b), Unfinished::Step { step, attempt: 0 }]
    );
    let Some(Event::Intent { request, .. }) = journal.event(b) else {
        panic!("B's intent");
    };
    assert_eq!(request, b"B");
}

#[test]
fn every_truncation_is_a_torn_tail_cut_at_a_row_boundary() {
    let bytes = every_row_bytes();
    let ends = row_ends();
    assert_eq!(ends.last(), Some(&bytes.len()));
    let all = every_row_events();
    for cut in 0..=bytes.len() {
        let journal = read(&bytes[..cut], RUN)
            .unwrap_or_else(|e| panic!("a cut at {cut} is torn, not corrupt: {e}"));
        let rows = ends.iter().take_while(|&&end| end <= cut).count();
        let valid = if rows == 0 { 0 } else { ends[rows - 1] };
        assert_eq!(journal.events(), &all[..rows], "cut at {cut}");
        assert_eq!(journal.valid_len(), valid);
        assert_eq!(journal.torn(), cut - valid);
    }
}

#[test]
fn a_zeroed_or_garbage_tail_is_torn() {
    let bytes = every_row_bytes();
    let ends = row_ends();
    assert_eq!(ends.last(), Some(&bytes.len()));
    let last = ends[ends.len() - 2];
    let tails: [Vec<u8>; 3] = [
        vec![0; 4096],
        (0..4096u32)
            .map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()[2])
            .collect(),
        b"hJ".repeat(2048),
    ];
    for tail in tails {
        // After the whole journal, and after a half-written last row.
        for prefix in [bytes.len(), last + (bytes.len() - last) / 2] {
            let mut image = bytes[..prefix].to_vec();
            image.extend_from_slice(&tail);
            let journal = read(&image, RUN).unwrap();
            let rows = ends.iter().take_while(|&&end| end <= prefix).count();
            assert_eq!(journal.events().len(), rows);
            assert_eq!(journal.valid_len(), ends[rows - 1]);
            assert_eq!(journal.torn(), image.len() - ends[rows - 1]);
        }
    }
}

#[test]
fn a_damaged_row_with_rows_after_it_is_refused() {
    let bytes = every_row_bytes();
    let ends = row_ends();
    assert_eq!(ends.last(), Some(&bytes.len()));
    let mut start = 0;
    for (row, &end) in ends.iter().enumerate() {
        for at in start..end {
            for bit in [0x01, 0x80] {
                let mut image = bytes.clone();
                image[at] ^= bit;
                let read = read(&image, RUN);
                if end == bytes.len() {
                    // The last row: indistinguishable from a torn write.
                    let journal = read.unwrap();
                    assert_eq!(journal.valid_len(), start);
                    assert_eq!(journal.torn(), end - start);
                } else {
                    let error = read.expect_err("a damaged interior row");
                    assert_eq!(
                        (error.offset, error.row),
                        (start, row as u64),
                        "byte {at}, bit {bit}: {}",
                        error.why
                    );
                }
            }
        }
        start = end;
    }
}

#[test]
fn another_runs_journal_is_refused_not_cut() {
    let bytes = every_row_bytes();
    let error = read(&bytes, RUN + 1).unwrap_err();
    assert_eq!((error.offset, error.row), (0, 0));
    // A row copied from another run fails its check.
    let mut other = Writer::create(Disk::default(), RUN + 1).unwrap();
    other
        .intent(0, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    let ours = Writer::create(Disk::default(), RUN).unwrap();
    let mut image = ours.sink().bytes.clone();
    let header = image.len();
    image.extend_from_slice(&other.sink().bytes[header..]);
    let journal = read(&image, RUN).unwrap();
    assert_eq!(
        (journal.events().len(), journal.torn()),
        (1, image.len() - header)
    );
}

#[test]
fn rows_the_rules_refuse_write_nothing() {
    let mut w = Writer::create(Disk::default(), RUN).unwrap();
    let call = w
        .intent(0, ("hd:Clock", "now"), Scope::Main, &[], None)
        .unwrap();
    let step = w.step_begin("s", &[]).unwrap();
    let len = w.sink().bytes.len();
    let refused = |r: io::Result<()>| {
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    };
    refused(w.result(Op(0), &[]));
    refused(w.result(Op(99), &[]));
    refused(w.abort(Op(0)));
    refused(w.step_retry(step, 2, &[]));
    refused(w.step_retry(call, 1, &[]));
    refused(w.step_end(step, 1, &StepOutcome::Returned(vec![])));
    refused(
        w.intent(
            1,
            ("hd:Clock", "now"),
            Scope::Step { step, attempt: 1 },
            &[],
            None,
        )
        .map(drop),
    );
    assert_eq!(w.sink().bytes.len(), len, "nothing written");
    // The writer still works, and an aborted call takes no result.
    w.abort(call).unwrap();
    refused(w.result(call, &[]));
    refused(w.abort(call));
    w.step_end(step, 0, &StepOutcome::Returned(vec![])).unwrap();
    refused(w.step_retry(step, 1, &[]));
    w.end(&End::Exit(0)).unwrap();
    refused(w.cancel(Scope::Main, 0));
    let journal = read(&w.sink().bytes, RUN).unwrap();
    assert_eq!(journal.events().len(), 6);
    assert!(
        Writer::resume(Disk::default(), RUN, &journal).is_err(),
        "an ended run takes no rows"
    );
}

/// Writes a header and six calls with their results on a disk with
/// `fault`: the rows acknowledged before the writer failed, and the disk.
fn crash(fault: Fault) -> (usize, Disk) {
    let disk = Disk {
        fault: Some(fault),
        ..Disk::default()
    };
    let mut w = Writer::create(disk, RUN).expect("faults start after the header");
    let mut acknowledged = 1;
    for i in 0u8..6 {
        let Ok(op) = w.intent(0, ("hd:Http", "send"), Scope::Main, &[i; 20], None) else {
            break;
        };
        acknowledged += 1;
        if w.result(op, &[i; 30]).is_err() {
            break;
        }
        acknowledged += 1;
    }
    assert!(
        w.cancel(Scope::Main, 0).is_err() || acknowledged == 13,
        "a failed writer takes no more rows"
    );
    (acknowledged, w.sink)
}

#[test]
fn a_crash_at_any_write_or_sync_keeps_every_acknowledged_row() {
    let full = {
        let (rows, disk) = crash(Fault::Sync { n: usize::MAX - 1 });
        assert_eq!(rows, 13);
        disk.bytes
    };
    let mut faults = Vec::new();
    for n in 1..13 {
        faults.push(Fault::Sync { n });
        for kept in [0, 1, 10, 19, 20, 30] {
            faults.push(Fault::Write { n, kept });
        }
    }
    for fault in faults {
        let (acknowledged, disk) = crash(fault);
        // A crash loses what no sync covered, or keeps any of it.
        for image in [&disk.bytes[..disk.durable], &disk.bytes[..]] {
            let journal = read(image, RUN)
                .unwrap_or_else(|e| panic!("{fault:?}: a crash leaves a torn tail: {e}"));
            assert!(journal.events().len() >= acknowledged, "{fault:?}");
            assert!(journal.events().len() <= acknowledged + 1, "{fault:?}");
            assert_eq!(
                &image[..journal.valid_len()],
                &full[..journal.valid_len()],
                "{fault:?}"
            );
        }
    }
}

#[test]
fn a_resumed_writer_appends_after_the_cut() {
    let mut w = Writer::create(Disk::default(), RUN).unwrap();
    let a = w
        .intent(
            0,
            ("hd:Clock", "sleep.start"),
            Scope::Main,
            &[1],
            Some(b"deadline"),
        )
        .unwrap();
    let mut image = w.sink().bytes.clone();
    image.extend_from_slice(&[0x68, 0x4a, 3, 0, 0]);
    let journal = read(&image, RUN).unwrap();
    assert_eq!(journal.torn(), 5);
    image.truncate(journal.valid_len());
    let disk = Disk {
        bytes: image,
        ..Disk::default()
    };
    let mut w = Writer::resume(disk, RUN, &journal).unwrap();
    w.result(a, b"slept").unwrap();
    let before = w.sink().bytes.len();
    // A known import is not named again, though the site is new.
    let b = w
        .intent(5, ("hd:Clock", "sleep.start"), Scope::Main, &[2], None)
        .unwrap();
    assert_eq!(w.sink().bytes.len() - before, 19 + 5 + 4);
    let journal = read(&w.sink().bytes, RUN).unwrap();
    assert_eq!(journal.events().len(), 4);
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(b)]
    );
}

/// Appends write each row once, and a read checks each byte a bounded
/// number of times, even across a long damaged or torn stretch.
#[test]
fn appends_and_reads_are_linear() {
    let mut w = Writer::create(Disk::default(), RUN).unwrap();
    for i in 0..2000u32 {
        let op = w
            .intent(0, ("hd:Http", "send"), Scope::Main, &i.to_le_bytes(), None)
            .unwrap();
        w.result(op, &[7; 40]).unwrap();
    }
    let disk = w.sink();
    assert_eq!(
        disk.appends.iter().sum::<usize>(),
        disk.bytes.len(),
        "no rewrite"
    );
    assert_eq!(disk.appends.len(), 4001, "one append per row");
    let rows = disk.bytes.clone();
    let checked = |image: &[u8]| {
        CHECKED.with(|c| c.set(0));
        let result = read(image, RUN).map(|j| j.events().len());
        (result, CHECKED.with(std::cell::Cell::get))
    };
    let (result, work) = checked(&rows);
    assert_eq!(result, Ok(4001));
    assert!(work <= rows.len() + 16, "{work} for {}", rows.len());
    // A torn tail of magic bytes: every other position starts a header.
    let mut torn = rows.clone();
    torn.extend(b"hJ".repeat(50_000));
    let (result, work) = checked(&torn);
    assert_eq!(result, Ok(4001));
    assert!(work <= rows.len() + 16 + 15 * 50_001, "{work}");
    // A damaged first row: everything after it is scanned once.
    let mut damaged = rows.clone();
    damaged[50] ^= 1;
    let (result, work) = checked(&damaged);
    assert!(matches!(result, Err(Corrupt { row: 1, .. })));
    assert!(work <= 16 * damaged.len(), "{work}");
}

#[test]
fn a_journal_starts_with_its_header() {
    assert_eq!(read(&[], RUN).map(|j| j.events().len()), Ok(0));
    let journal: Journal = read(&[], RUN).unwrap();
    assert!(Writer::resume(Disk::default(), RUN, &journal).is_err());
}

#[test]
fn a_pending_start_names_its_handle_until_its_result_or_abort() {
    let mut w = Writer::create(Disk::default(), RUN).unwrap();
    let start = |w: &mut Writer<Disk>| {
        w.intent(0, ("hd:Http", "send.start"), Scope::Main, b"GET", None)
            .unwrap()
    };
    let (a, b) = (start(&mut w), start(&mut w));
    w.pending(a, 3).unwrap();
    let len = w.sink().bytes.len();
    let refused = |r: io::Result<()>| {
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    };
    // A live handle names one call, and a call is pending once.
    refused(w.pending(b, 3));
    refused(w.pending(a, 4));
    refused(w.pending(Op(0), 5));
    assert_eq!(w.sink().bytes.len(), len, "nothing written");
    w.pending(b, 7).unwrap();
    let journal = read(&w.sink().bytes, RUN).unwrap();
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(a), Unfinished::Intent(b)]
    );
    assert_eq!(journal.pending_handle(a), Some(3));
    assert_eq!(journal.pending_handle(b), Some(7));
    assert_eq!(journal.handle_end(), 8);
    // Its finish's reply ends the call and frees the handle; an abort
    // does too.
    w.result(a, b"200").unwrap();
    w.abort(b).unwrap();
    refused(w.result(b, b"late"));
    let c = start(&mut w);
    w.pending(c, 3).unwrap();
    let journal = read(&w.sink().bytes, RUN).unwrap();
    assert_eq!(
        journal.unfinished().collect::<Vec<_>>(),
        [Unfinished::Intent(c)]
    );
    assert_eq!(journal.pending_handle(a), None);
    assert_eq!(journal.pending_handle(c), Some(3));
    assert_eq!(journal.handle_end(), 8);
    // A resumed writer keeps the handles: 3 is still live.
    let mut resumed = Writer::resume(Disk::default(), RUN, &journal).unwrap();
    let d = Op(journal.events().len() as u64);
    resumed
        .intent(0, ("hd:Http", "send.start"), Scope::Main, b"GET", None)
        .unwrap();
    refused(resumed.pending(d, 3));
    resumed.pending(d, 8).unwrap();
}

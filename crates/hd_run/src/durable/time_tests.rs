//! Durable time on a test clock (`cli.resume.time.sleep`,
//! `cli.resume.time.monotonic.base`): no test sleeps or polls a timer.

use std::sync::{Arc, Mutex};

use super::*;
use crate::durable::{
    Before, Call, Engine, Part, Probe, Repair, Scope, Ticket, Tier1, Writer, read,
};

const RUN: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;
const SECOND: Duration = Duration::from_secs(1);
const HOUR: Duration = Duration::from_secs(3600);

/// A process's clocks, which the test moves: the wall clock, and a
/// monotonic reading from an origin of the process's own.
#[derive(Clone, Debug)]
struct Test(Arc<Mutex<(SystemTime, Duration)>>);

impl Test {
    /// A process started at `wall`, whose monotonic clock reads `reading`.
    fn process(wall: SystemTime, reading: Duration) -> Test {
        Test(Arc::new(Mutex::new((wall, reading))))
    }
    /// Time passes: both clocks move.
    fn pass(&self, d: Duration) {
        let mut c = self.0.lock().unwrap();
        c.0 += d;
        c.1 += d;
    }
    /// The wall clock is set to `wall`; the monotonic clock does not move.
    fn set_wall(&self, wall: SystemTime) {
        self.0.lock().unwrap().0 = wall;
    }
}

impl Clocks for Test {
    fn wall(&self) -> SystemTime {
        self.0.lock().unwrap().0
    }
    fn monotonic(&self) -> Duration {
        self.0.lock().unwrap().1
    }
}

struct NoProbe;

impl Probe for NoProbe {
    fn probe(&mut self, module: &str, name: &str, _: &[u8]) -> std::io::Result<Vec<u8>> {
        panic!("no probe expected: {module} {name}")
    }
}

fn origin() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000)
}

const MONOTONIC: Call<'static> = Call {
    import: 0,
    module: "hd:Clock",
    name: "monotonic",
    part: Part::Call,
    request: b"",
};

/// The program reads `monotonic()`: the reading the engine serves.
fn read_monotonic(e: &mut Tier1<Vec<u8>>) -> Duration {
    match e.before(&MONOTONIC, &mut NoProbe).unwrap() {
        Before::Serve(reply) => reading_of(&reply).expect("an Instant"),
        other => panic!("not served: {other:?}"),
    }
}

/// A resume, in a new process with `clocks`, of the journal `bytes`.
fn resume(bytes: &[u8], clocks: &Test) -> Tier1<Vec<u8>> {
    let journal = read(bytes, RUN).unwrap();
    let writer = Writer::resume(bytes.to_vec(), RUN, &journal).unwrap();
    Tier1::resume_timed(&journal, writer, origin(), Box::new(clocks.clone())).unwrap()
}

fn leb(v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    hd_base::leb::put(&mut out, v);
    out
}

#[test]
fn monotonic_time_counts_downtime_and_never_goes_back_across_restarts() {
    // The run starts in a process whose clock reads 100 s.
    let first = Test::process(origin(), 100 * SECOND);
    let mut e = Tier1::timed(
        Writer::create(Vec::new(), RUN).unwrap(),
        Box::new(first.clone()),
    );
    first.pass(5 * SECOND);
    assert_eq!(read_monotonic(&mut e), 5 * SECOND);
    let bytes = e.journal().sink().clone();

    // Killed, and resumed an hour later in a process whose clock reads
    // 7 s. The replay serves the recorded reading; live, the run's time
    // counts the hour.
    let second = Test::process(origin() + 5 * SECOND + HOUR, 7 * SECOND);
    let mut e = resume(&bytes, &second);
    e.resume(&mut NoProbe).unwrap();
    assert_eq!(read_monotonic(&mut e), 5 * SECOND);
    assert!(!e.replaying());
    assert_eq!(read_monotonic(&mut e), HOUR + 5 * SECOND);
    second.pass(2 * SECOND);
    assert_eq!(read_monotonic(&mut e), HOUR + 7 * SECOND);
    // The wall clock jumps a day either way after the resume: the run's
    // time follows the monotonic clock only.
    second.set_wall(origin() + 24 * HOUR);
    second.pass(SECOND);
    assert_eq!(read_monotonic(&mut e), HOUR + 8 * SECOND);
    second.set_wall(origin());
    assert_eq!(read_monotonic(&mut e), HOUR + 8 * SECOND);
    let bytes = e.journal().sink().clone();

    // Resumed again with the wall clock set back, before the last
    // reading, and even before the run's start: the last reading holds.
    for wall in [origin() + 10 * SECOND, origin() - HOUR] {
        let third = Test::process(wall, Duration::ZERO);
        let mut e = resume(&bytes, &third);
        e.resume(&mut NoProbe).unwrap();
        for recorded in [5 * SECOND, HOUR + 5 * SECOND, HOUR + 7 * SECOND] {
            assert_eq!(read_monotonic(&mut e), recorded);
        }
        assert_eq!(read_monotonic(&mut e), HOUR + 8 * SECOND);
        assert_eq!(read_monotonic(&mut e), HOUR + 8 * SECOND);
        assert!(!e.replaying());
        assert_eq!(read_monotonic(&mut e), HOUR + 8 * SECOND);
        third.pass(SECOND);
        assert_eq!(read_monotonic(&mut e), HOUR + 9 * SECOND);
    }
}

#[test]
fn a_reading_in_flight_at_the_crash_is_the_runs_time_at_the_resume() {
    let mut w = Writer::create(Vec::new(), RUN).unwrap();
    w.intent(0, ("hd:Clock", "monotonic"), Scope::Main, b"", None)
        .unwrap();
    let bytes = w.sink().clone();
    let clocks = Test::process(origin() + 2 * HOUR, 3 * SECOND);
    let mut e = resume(&bytes, &clocks);
    e.resume(&mut NoProbe).unwrap();
    // Not the new process's 3 s.
    assert_eq!(read_monotonic(&mut e), 2 * HOUR);
    let journal = read(e.journal().sink(), RUN).unwrap();
    assert_eq!(journal.unfinished().count(), 0);
    assert_eq!(last_reading(&journal), 2 * HOUR);
}

#[test]
fn a_ten_hour_sleep_resumes_for_what_is_left_beside_another_call_in_flight() {
    let clocks = Test::process(origin(), Duration::ZERO);
    let mut e = Tier1::timed(
        Writer::create(Vec::new(), RUN).unwrap(),
        Box::new(clocks.clone()),
    );
    let request = leb(u64::try_from((10 * HOUR).as_nanos()).unwrap());
    let sleep = Call {
        import: 1,
        module: "hd:Clock",
        name: "sleep.start",
        part: Part::Start,
        request: &request,
    };
    let get = Call {
        import: 2,
        module: "hd:pkg:cell",
        name: "get.start",
        part: Part::Start,
        request: b"k",
    };
    // Both start and are pending, on handles 2 and 3.
    for (call, handle) in [(&sleep, 2), (&get, 3)] {
        let Before::Dispatch(t) = e.before(call, &mut NoProbe).unwrap() else {
            panic!("not dispatched")
        };
        let mut pending = leb(1);
        pending.extend(leb(handle));
        e.after(call, t, &pending).unwrap();
    }
    let bytes = e.journal().sink().clone();

    // Killed at 3 h and resumed: the sleep is set for the 7 h left, the
    // other call is sent again. Killed again at 9 h 30 min, then resumed
    // after its deadline.
    for (at, left) in [
        (3 * HOUR, 7 * HOUR),
        (9 * HOUR + 30 * 60 * SECOND, 30 * 60 * SECOND),
        (11 * HOUR, Duration::ZERO),
    ] {
        let later = Test::process(origin() + at, Duration::ZERO);
        let mut e = resume(&bytes, &later);
        let repairs = e.resume(&mut NoProbe).unwrap();
        let resent: Vec<_> = repairs
            .repairs
            .iter()
            .map(|r| match r {
                Repair::Resend { name, handle, .. } => (name.as_str(), *handle),
                other @ Repair::Settled { .. } => panic!("not a resend: {other:?}"),
            })
            .collect();
        assert_eq!(resent, [("sleep.start", 2), ("get.start", 3)]);
        let Before::Resend(Ticket(_), nanos) = e.before(&sleep, &mut NoProbe).unwrap() else {
            panic!("not a resend")
        };
        assert_eq!(
            nanos,
            leb(u64::try_from(left.as_nanos()).unwrap()),
            "at {at:?}"
        );
    }
}

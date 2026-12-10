//! Durable time (decision 4 and "Durable time" of the durable design):
//! a run's time goes on while it is stopped. A sleep keeps its deadline
//! on the wall clock, recorded in its intent, and a resume waits only
//! what remains of it ([`super::sleep_remaining`]). `monotonic()` reads
//! a timeline of the run, not of the process: it starts at 0 when the
//! run starts, and a resume continues it from
//! `max(last recorded reading, wall_now - run_origin)`, computed once,
//! plus the process's monotonic time since. So it counts the downtime,
//! never goes backwards, and a wall-clock step after the resume does not
//! move it.
//!
//! The engine reads its clocks through [`Clocks`], so a test can set
//! them: no test sleeps.
//!
//! Reference: Temporal and Restate serve a workflow's time from the
//! history that recorded it. A resumed run's monotonic base follows
//! `CLOCK_BOOTTIME`: it keeps counting through a suspend, and the
//! maximum with the last reading keeps it monotonic, as `Instant::now`
//! saturates on platforms whose clock can step back.
//!
//! Cost: a reading is two clock reads and an addition. A resume finds
//! the last recorded reading in its one pass over the journal.

use std::fmt;
use std::time::{Duration, SystemTime};

use hd_host_abi::wire::types::Instant;
use hd_host_abi::wire::{Dec, Wire, encode};

use super::{Event, Journal};

/// The clocks the engine reads.
pub trait Clocks: Send + fmt::Debug {
    /// The wall clock.
    fn wall(&self) -> SystemTime;
    /// A monotonic reading, from a fixed origin of this process.
    fn monotonic(&self) -> Duration;
}

/// The system's clocks.
#[derive(Debug)]
pub struct SystemClocks(std::time::Instant);

impl Default for SystemClocks {
    fn default() -> SystemClocks {
        SystemClocks(std::time::Instant::now())
    }
}

impl Clocks for SystemClocks {
    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
    fn monotonic(&self) -> Duration {
        self.0.elapsed()
    }
}

/// A run's monotonic timeline in this process: `base` at the process's
/// reading `since`, never below `last`.
#[derive(Debug, Default)]
pub(crate) struct Timeline {
    base: Duration,
    since: Duration,
    last: Duration,
}

impl Timeline {
    /// The timeline from the program's start in this process: a fresh
    /// run's 0, or a resume's `max(last, wall_now - origin)`, where
    /// `last` is the last reading the journal records and `origin` the
    /// run's start (an unknown origin gives `last`).
    pub(crate) fn start(
        clocks: &dyn Clocks,
        last: Duration,
        origin: Option<SystemTime>,
    ) -> Timeline {
        let since_origin = origin
            .and_then(|o| clocks.wall().duration_since(o).ok())
            .unwrap_or_default();
        Timeline {
            base: last.max(since_origin),
            since: clocks.monotonic(),
            last,
        }
    }

    /// The reading now.
    pub(crate) fn reading(&mut self, clocks: &dyn Clocks) -> Duration {
        let now = self.base + clocks.monotonic().saturating_sub(self.since);
        self.last = self.last.max(now);
        self.last
    }
}

/// Whether a call is `Clock.monotonic`, which the engine answers from
/// the run's timeline.
pub(crate) fn is_monotonic(module: &str, name: &str) -> bool {
    (module, name) == ("hd:Clock", "monotonic")
}

/// A `monotonic` call's reply for `reading`.
pub(crate) fn reply(reading: Duration) -> Vec<u8> {
    let instant = Instant {
        seconds: i64::try_from(reading.as_secs()).unwrap_or(i64::MAX),
        nanos: reading.subsec_nanos(),
    };
    super::decide::reply("monotonic", encode(&instant).done())
}

/// The last `monotonic` reading `journal` records, in one pass; 0 when
/// it records none.
pub(crate) fn last_reading(journal: &Journal) -> Duration {
    let mut last = Duration::ZERO;
    for event in journal.events() {
        let Event::Result { op, reply } = event else {
            continue;
        };
        let Some(Event::Intent { import, .. }) = journal.event(*op) else {
            continue;
        };
        let monotonic = journal
            .import(*import)
            .is_some_and(|(module, name)| is_monotonic(module, name));
        if let Some(reading) = reading_of(reply).filter(|_| monotonic) {
            last = last.max(reading);
        }
    }
    last
}

/// The reading a `monotonic` call's recorded reply holds.
fn reading_of(reply: &[u8]) -> Option<Duration> {
    let mut at = 0;
    hd_base::leb::get(reply, &mut at, 64)?;
    let instant = Instant::dec(&mut Dec::new(reply.get(at..)?)).ok()?;
    let seconds = u64::try_from(instant.seconds).ok()?;
    Some(Duration::new(seconds, instant.nanos))
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;

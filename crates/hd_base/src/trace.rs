//! A timing trace (#1802 draft 31): with `HD_TRACE=FILE`, `hd` records one
//! event per scheduler task and per named serial phase, and one total per
//! timed lock ([`Wait`]), and writes them as
//! Chrome trace-event JSON, the format of Clang's `-ftime-trace` and
//! rustc's `-Z self-profile` converters, which Perfetto opens. Off, a span
//! costs one relaxed load; on, two clock reads and one locked push.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Instant> = OnceLock::new();
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static THREADS: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// This thread's number in the trace, given on its first event.
    static THREAD: u32 = THREADS.fetch_add(1, Ordering::Relaxed);
}

/// One complete event: what ran, its kind (`task` or `phase`), its thread,
/// and its start and length in µs from [`start`].
pub struct Event {
    pub name: String,
    pub cat: &'static str,
    pub thread: u32,
    pub start_us: u64,
    pub dur_us: u64,
}

/// Turns the trace on for the rest of the process; times count from now.
pub fn start() {
    START.get_or_init(Instant::now);
    ON.store(true, Ordering::Relaxed);
}

/// A running span: recorded when it drops, if the trace is on.
pub struct Span(Option<(String, &'static str, Instant)>);

/// Whether the trace is on.
#[must_use]
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Starts a span of kind `cat`; `name` is made only when the trace is on.
#[must_use]
pub fn span(cat: &'static str, name: impl FnOnce() -> String) -> Span {
    Span(
        ON.load(Ordering::Relaxed)
            .then(|| (name(), cat, Instant::now())),
    )
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some((name, cat, at)) = self.0.take() else {
            return;
        };
        let end = Instant::now();
        let origin = *START.get_or_init(|| at);
        let us =
            |t: Instant| u64::try_from(t.duration_since(origin).as_micros()).unwrap_or(u64::MAX);
        let thread = THREAD.with(|t| *t);
        let event = Event {
            name,
            cat,
            thread,
            start_us: us(at),
            dur_us: us(end) - us(at),
        };
        EVENTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    }
}

/// Takes the events of a program that this process runs, whose clock says `now`
/// and whose threads have numbers of their own.
///
/// cost: one step an event, under the events' lock.
pub fn adopt(now: u64, events: impl IntoIterator<Item = Event>) {
    let origin = *START.get_or_init(Instant::now);
    let here = u64::try_from(origin.elapsed().as_micros()).unwrap_or(u64::MAX);
    let mut events: Vec<Event> = events.into_iter().collect();
    let threads = events.iter().map(|e| e.thread + 1).max().unwrap_or(0);
    let first = THREADS.fetch_add(threads, Ordering::Relaxed);
    for event in &mut events {
        event.thread += first;
        event.start_us = here.saturating_sub(now.saturating_sub(event.start_us));
    }
    EVENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .append(&mut events);
}

/// A shared lock whose waits the trace totals (#2632).
#[derive(Clone, Copy)]
pub enum Wait {
    /// The disk cache's snapshot, taken by every entry read.
    CacheGet,
}

const WAITS: [&str; 1] = ["cache get"];
/// Per [`Wait`]: the locks taken and the ns spent taking them.
static WAITED: [(AtomicU64, AtomicU64); 1] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; 1];

/// Takes a lock with `acquire`, adding its wait to `lock`'s total while
/// the trace is on. Off, it costs one relaxed load.
pub fn wait<T>(lock: Wait, acquire: impl FnOnce() -> T) -> T {
    if !ON.load(Ordering::Relaxed) {
        return acquire();
    }
    let at = Instant::now();
    let guard = acquire();
    let ns = u64::try_from(at.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let (taken, waited) = &WAITED[lock as usize];
    taken.fetch_add(1, Ordering::Relaxed);
    waited.fetch_add(ns, Ordering::Relaxed);
    guard
}

/// Every event recorded so far, in order of their ends, then one `wait`
/// event per [`Wait`] lock taken: its total wait as its length, and the
/// locks taken in its name.
#[must_use]
pub fn take() -> Vec<Event> {
    let mut events = std::mem::take(
        &mut *EVENTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for (name, (taken, waited)) in WAITS.iter().zip(&WAITED) {
        let taken = taken.swap(0, Ordering::Relaxed);
        if taken > 0 {
            events.push(Event {
                name: format!("{name} lock: {taken} taken"),
                cat: "wait",
                thread: 0,
                start_us: 0,
                dur_us: waited.swap(0, Ordering::Relaxed) / 1000,
            });
        }
    }
    events
}

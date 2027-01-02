//! Threads for calls that wait in the system and cannot be ended, such as the open of
//! a FIFO (`std-fs.special-file`).
//!
//! A call goes to a thread that is free, or else to a new one, so calls that wait for
//! each other all run, however many they are. A thread ends after ten seconds with
//! nothing to do, as those of tokio's `spawn_blocking` and of Go's scheduler do once
//! they are idle. The first call starts the first thread.
//!
//! Cost: a lock for each call, and one thread for each that waits.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Calls {
    /// What no thread has taken yet: never more than `free`.
    queued: VecDeque<Job>,
    /// The threads that wait for a call, one that a call woke included until it
    /// takes it.
    free: usize,
}

static CALLS: Mutex<Calls> = Mutex::new(Calls {
    queued: VecDeque::new(),
    free: 0,
});
static QUEUED: Condvar = Condvar::new();
static STARTED: AtomicBool = AtomicBool::new(false);
const IDLE: Duration = Duration::from_secs(10);

/// Whether this process has started a thread for such a call.
#[must_use]
pub fn pool_started() -> bool {
    STARTED.load(Ordering::SeqCst)
}

/// Runs `job` on a thread of its own, or drops it and says why there is none.
pub(crate) fn run(job: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let job: Job = Box::new(job);
    let mut calls = CALLS.lock().unwrap_or_else(PoisonError::into_inner);
    if calls.free > calls.queued.len() {
        calls.queued.push_back(job);
        drop(calls);
        QUEUED.notify_one();
        return Ok(());
    }
    drop(calls);
    STARTED.store(true, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("hd-blocking".into())
        // cost: one thread for each call that finds none free.
        .spawn(move || work(job))
        .map(drop)
        .map_err(|error| format!("a thread cannot start: {error}"))
}

fn work(first: Job) {
    let mut next = Some(first);
    while let Some(job) = next {
        // A panic is the call's alone, whose answer it drops.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        let mut calls = CALLS.lock().unwrap_or_else(PoisonError::into_inner);
        calls.free += 1;
        let (mut calls, _) = QUEUED
            .wait_timeout_while(calls, IDLE, |calls| calls.queued.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        calls.free -= 1;
        next = calls.queued.pop_front();
    }
}

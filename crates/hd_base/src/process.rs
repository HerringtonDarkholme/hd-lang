//! Coordinate native descriptor creation with process creation on Apple.
//!
//! Rust uses pipe followed by fcntl(CLOEXEC) there. Like Go's `ForkLock`,
//! every spawn and every explicit pipe setup uses one process-wide lock.
//! Unlike Go's separate pipe/fork operations, Rust creates `Stdio` pipes inside
//! spawn, so one exclusive lock covers both. Never hold it while waiting,
//! feeding stdin, draining output, or running asynchronous work.

use std::io;

/// The Apple descriptor/spawn exclusion domain. Prefer [`synchronized`].
/// Public so a deterministic regression can verify exclusion inside the
/// actual pipe-to-CLOEXEC gap without a production test hook.
#[cfg(target_vendor = "apple")]
pub static FORK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run one native spawn or explicit pipe creation through the shared domain.
/// On other targets, retain the original operation without locking.
// cost: O(1) lock work per Apple operation, no scan or accumulated state;
// the critical section is only descriptor setup/spawn, never child lifetime.
pub fn synchronized<T>(operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    #[cfg(target_vendor = "apple")]
    let _guard = match FORK_LOCK.lock() {
        Ok(guard) => guard,
        // No protected data can be corrupted by a panic: the OS owns the
        // descriptors and their RAII owners close them during unwinding.
        Err(poisoned) => poisoned.into_inner(),
    };
    operation()
}

/// Create both CLOEXEC endpoints before another hd thread can spawn.
pub fn pipe() -> io::Result<(io::PipeReader, io::PipeWriter)> {
    synchronized(io::pipe)
}

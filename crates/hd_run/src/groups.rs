//! The process groups of the children a run started, which an unhandled
//! SIGINT, SIGTERM or SIGHUP kills before `hd` takes the signal's default
//! action (`cli.cancel.kill`). Each child leads a group of its own, so a
//! terminal's Ctrl-C does not reach it, and nothing else would end it when
//! `hd` dies.
//!
//! The signal handler reads the groups while any thread may be inside an
//! allocator or holding a lock, so the table is a list of slots that is
//! only ever pushed to, each slot an atomic process-group ID (0 when
//! free): the handler loads and sends `kill(2)`, both async-signal-safe,
//! and never allocates or locks. A registration takes a free slot, or
//! pushes a new one; a slot is never freed, so the list holds as many
//! slots as the most children that were alive at once, and has no fixed
//! limit. The work of a registration is linear in that peak; the handler's
//! too.
//!
//! The groups get SIGKILL, not the signal `hd` heard: a child that handles
//! or ignores SIGINT would otherwise outlive `hd`, and the program itself
//! runs no cleanup either.
//!
//! A child's slot is set right after its spawn and cleared right after its
//! reap. A signal between the child's start and the set leaves that child
//! running; one between the reap and the clear sends SIGKILL to a group
//! ID the system may have reused only if it wrapped through its whole
//! process-ID space in that time.

use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

struct Slot {
    pgid: AtomicI32,
    next: AtomicPtr<Slot>,
}

static HEAD: AtomicPtr<Slot> = AtomicPtr::new(std::ptr::null_mut());

/// A live child's group in the table until the lease drops.
pub struct Lease(&'static Slot);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.pgid.store(0, Ordering::SeqCst);
    }
}

/// The slots, from the most recently pushed.
fn slots() -> impl Iterator<Item = &'static Slot> {
    let mut at = HEAD.load(Ordering::Acquire);
    std::iter::from_fn(move || {
        let slot = leaked(std::ptr::NonNull::new(at)?);
        at = slot.next.load(Ordering::Acquire);
        Some(slot)
    })
}

/// The `&'static` a leaked slot's pointer stands for.
#[allow(unsafe_code)]
fn leaked(slot: std::ptr::NonNull<Slot>) -> &'static Slot {
    // SAFETY: every pointer the list holds came from `Box::leak` and is
    // never freed or written through, so it stays valid and shared.
    unsafe { slot.as_ref() }
}

/// Records the process group `pgid` (a child's ID, which leads it) until
/// the lease drops, and installs the signal actions that kill it
/// (`crate::signals`).
///
/// # Errors
/// The signal actions failing to install.
pub fn register(pgid: i32) -> Result<Lease, String> {
    crate::signals::install()?;
    for slot in slots() {
        if slot
            .pgid
            .compare_exchange(0, pgid, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return Ok(Lease(slot));
        }
    }
    let slot: &'static Slot = Box::leak(Box::new(Slot {
        pgid: AtomicI32::new(pgid),
        next: AtomicPtr::new(std::ptr::null_mut()),
    }));
    let mut head = HEAD.load(Ordering::Acquire);
    loop {
        slot.next.store(head, Ordering::Release);
        match HEAD.compare_exchange_weak(
            head,
            std::ptr::from_ref(slot).cast_mut(),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Ok(Lease(slot)),
            Err(now) => head = now,
        }
    }
}

/// Sends SIGKILL to every recorded group. Async-signal-safe: atomic loads
/// and `kill(2)` only.
pub(crate) fn kill_all() {
    for slot in slots() {
        let pgid = slot.pgid.load(Ordering::SeqCst);
        if let Some(group) = rustix::process::Pid::from_raw(pgid) {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }
}

/// The groups recorded now, for tests.
#[cfg(test)]
fn live() -> Vec<i32> {
    slots()
        .map(|slot| slot.pgid.load(Ordering::SeqCst))
        .filter(|&pgid| pgid != 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slot a lease gave back is taken again: the list grows only to
    /// the most leases alive at once.
    #[test]
    fn slots_are_reused_and_grow_only_to_the_live_peak() {
        // A group ID no process holds here, so `kill_all` is harmless.
        let base = i32::MAX - 64;
        let count = || slots().count();
        let before = count();
        let leases: Vec<_> = (0..8)
            .map(|k| register(base + k).expect("signal actions"))
            .collect();
        let peak = count();
        assert!(peak <= before + 8, "{peak} {before}");
        for k in 0..8 {
            assert!(live().contains(&(base + k)));
        }
        drop(leases);
        for _ in 0..4 {
            let again: Vec<_> = (0..8)
                .map(|k| register(base + k).expect("signal actions"))
                .collect();
            assert_eq!(count(), peak, "freed slots are taken again");
            drop(again);
        }
        assert!(live().iter().all(|&pgid| pgid < base));
    }
}

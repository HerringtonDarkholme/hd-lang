//! The process-wide work signal of the generated scale check (#1880,
//! `tools/src/metrics_scale.hd`): one table of named counters, off
//! unless [`start`] turns it on. The compiler's stages and the link
//! feed their counters, the table hasher counts each hash it starts, and `hd`'s
//! allocator counts allocations and their bytes. A serial run does the
//! same work in the same order each time, so each counter is
//! deterministic and two input sizes compare without timing noise.
//!
//! Cost: one relaxed load and a predicted branch per site while off; one
//! relaxed add while on. Memory is the fixed table.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

macro_rules! counters {
    ($($variant:ident = $name:literal,)*) => {
        /// One counter of the table, named in the report by
        /// [`Counter::name`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Counter {
            $($variant,)*
        }

        impl Counter {
            /// Every counter, in report order.
            pub const ALL: &'static [Counter] = &[$(Counter::$variant,)*];

            /// The counter's name in the report.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Counter::$variant => $name,)*
                }
            }
        }
    };
}

counters! {
    Allocs = "allocs",
    AllocBytes = "alloc_bytes",
    Hashes = "hashes",
    EntryLookups = "entry_lookups",
    DiscoveredFiles = "discovered_files",
    LexedBytes = "lexed_bytes",
    UnitsEmitted = "units_emitted",
    UnitsReused = "units_reused",
    LinkedFunctions = "linked_functions",
    StageJobs = "stage_jobs",
    StageIfaces = "stage_ifaces",
    StageCalls = "stage_calls",
    StageOptJobs = "stage_opt_jobs",
    StageUnits = "stage_units",
    StageBodies = "stage_bodies",
    StageCopies = "stage_copies",
    StageCopiedBytes = "stage_copied_bytes",
    StageFuel = "stage_fuel",
    StageParses = "stage_parses",
    StageInterfaces = "stage_interfaces",
    // A build for hd's own engine: the instructions of the stage that makes
    // QBE's input, then the blocks that QBE's code runs and the bytes that it
    // fills, copies and compares.
    NativeFuel = "native_fuel",
    QbeBlocks = "qbe_blocks",
    QbeBytes = "qbe_bytes",
}

static ON: AtomicBool = AtomicBool::new(false);
static COUNTS: [AtomicU64; Counter::ALL.len()] = [const { AtomicU64::new(0) }; Counter::ALL.len()];

/// Adds `n` units to `counter` while the signal is on.
#[inline]
pub fn add(counter: Counter, n: u64) {
    if ON.load(Ordering::Relaxed) && !QUIET.get() {
        COUNTS[counter as usize].fetch_add(n, Ordering::Relaxed);
    }
}

thread_local! {
    /// Whether this thread's work is left out ([`uncounted`]). An allocator
    /// reads it, so it allocates nothing.
    static QUIET: Cell<bool> = const { Cell::new(false) };
}

/// Turns the signal on for the rest of the process, from zero.
pub fn start() {
    for count in &COUNTS {
        count.store(0, Ordering::Relaxed);
    }
    ON.store(true, Ordering::Relaxed);
}

/// Whether the signal was started, inside a window of [`uncounted`] too: what
/// is built to be counted, as a stage's image, does not depend on the window.
#[must_use]
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Runs `f` with this thread's work left out, whether it returns or panics.
/// That is work which is not a function of the program: the disk cache's file
/// names and its time-bounded maintenance, or a wait for another thread, which
/// starts when the scheduler says. Another thread's work is still counted, so
/// it does not matter which part of it runs while `f` does.
pub fn uncounted<R>(f: impl FnOnce() -> R) -> R {
    struct Window(bool);
    impl Drop for Window {
        fn drop(&mut self) {
            QUIET.set(self.0);
        }
    }
    // An outer window stays open after an inner one.
    let _window = Window(QUIET.replace(true));
    f()
}

/// Each counter's name and total so far, in [`Counter::ALL`] order.
#[must_use]
pub fn totals() -> Vec<(&'static str, u64)> {
    Counter::ALL
        .iter()
        .map(|&c| (c.name(), COUNTS[c as usize].load(Ordering::Relaxed)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Counter, add, start, totals};

    #[test]
    fn counts_only_after_start_and_names_every_counter_once() {
        // One test owns the process-wide table, so the order is fixed.
        add(Counter::Hashes, 5);
        start();
        add(Counter::LinkedFunctions, 2);
        // Another thread counts while this one's window is open.
        super::uncounted(|| {
            // cost: one thread, which adds once.
            std::thread::spawn(|| add(Counter::LinkedFunctions, 1))
                .join()
                .unwrap();
            super::uncounted(|| add(Counter::LinkedFunctions, 7));
            add(Counter::LinkedFunctions, 7);
        });
        assert!(super::on());
        let failed = std::panic::catch_unwind(|| super::uncounted(|| panic!("in a window")));
        assert!(failed.is_err());
        add(Counter::LinkedFunctions, 2);
        let mut set = crate::HashSet::default();
        set.insert(1u32);
        let all = totals();
        assert_eq!(all.len(), Counter::ALL.len());
        let names: std::collections::BTreeSet<_> = all.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), all.len());
        assert!(all.contains(&("linked_functions", 5)));
        // The table hasher counts each hash it starts; other tests running
        // beside this one may add theirs.
        assert!(all.iter().any(|&(n, c)| n == "hashes" && c >= 1));
    }
}

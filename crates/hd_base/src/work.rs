//! The process-wide work signal of the generated scale check (#1880,
//! `tools/src/metrics_scale.hd`): one table of named counters, off
//! unless [`start`] turns it on. Every opt-in `work::count_*` site of the
//! compiler feeds its counter here as well as its own thread-local
//! measurement, the table hasher counts each hash it starts, and `hd`'s
//! allocator counts allocations and their bytes. A serial run does the
//! same work in the same order each time, so each counter is
//! deterministic and two input sizes compare without timing noise.
//!
//! Cost: one relaxed load and a predicted branch per site while off; one
//! relaxed add while on. Memory is the fixed table.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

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
    IndexedBytes = "indexed_bytes",
    ScopeProbes = "scope_probes",
    LocalBodyChecks = "local_body_checks",
    ItemBodyChecks = "item_body_checks",
    EnvClauses = "env_clauses",
    JoinWork = "join_work",
    HeaderTypes = "header_types",
    HeldTypes = "held_types",
    DecisionRows = "decision_rows",
    SolveWork = "solve_work",
    EnumSteps = "enum_steps",
    Control = "control",
    TraitLookup = "trait_lookup",
    TypeNodes = "type_nodes",
    LoopScans = "loop_scans",
    RootLookups = "root_lookups",
    ItemDecodes = "item_decodes",
    EntryLookups = "entry_lookups",
    DiscoveredFiles = "discovered_files",
    LocalProbes = "local_probes",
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

/// A crate's own per-thread count, which a test takes over a scope with
/// [`count`] and code feeds with [`tally`]: a `thread_local!` cell.
pub type Local = std::thread::LocalKey<Cell<Option<u64>>>;

/// The scoped counts being taken on any thread. While it is zero, as in
/// every build but a counting test, [`tally`] returns after one relaxed
/// load, not a thread-local lookup, which is a call on macOS: the
/// counters sit in the backend's per-instruction loops.
static TAKING: AtomicUsize = AtomicUsize::new(0);

/// Runs `run` with `counter` counting on this thread, and its count. A
/// count taken around this one includes it.
pub fn count<R>(counter: &'static Local, run: impl FnOnce() -> R) -> (R, u64) {
    struct Restore(&'static Local, Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let work = self.0.get().unwrap_or(0);
            self.0.set(self.1.map(|outer| outer + work));
            TAKING.fetch_sub(1, Ordering::Relaxed);
        }
    }
    TAKING.fetch_add(1, Ordering::Relaxed);
    let restore = Restore(counter, counter.replace(Some(0)));
    let result = run();
    let work = counter.get().unwrap_or(0);
    drop(restore);
    (result, work)
}

/// Adds `n` to `counter`, when one is being taken.
#[inline]
pub fn tally(counter: &'static Local, n: usize) {
    if TAKING.load(Ordering::Relaxed) == 0 {
        return;
    }
    counter.with(|c| {
        if let Some(w) = c.get() {
            c.set(Some(w + n as u64));
        }
    });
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
        add(Counter::Control, 2);
        // Another thread counts while this one's window is open.
        super::uncounted(|| {
            // cost: one thread, which adds once.
            std::thread::spawn(|| add(Counter::Control, 1))
                .join()
                .unwrap();
            super::uncounted(|| add(Counter::Control, 7));
            add(Counter::Control, 7);
        });
        assert!(super::on());
        let failed = std::panic::catch_unwind(|| super::uncounted(|| panic!("in a window")));
        assert!(failed.is_err());
        add(Counter::Control, 2);
        let mut set = crate::HashSet::default();
        set.insert(1u32);
        let all = totals();
        assert_eq!(all.len(), Counter::ALL.len());
        let names: std::collections::BTreeSet<_> = all.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), all.len());
        assert!(all.contains(&("control", 5)));
        // The table hasher counts each hash it starts; other tests running
        // beside this one may add theirs.
        assert!(all.iter().any(|&(n, c)| n == "hashes" && c >= 1));
    }
}

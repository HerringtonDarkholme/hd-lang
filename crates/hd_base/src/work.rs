//! The process-wide work signal of the generated scale check (#1880,
//! `tools/src/metrics_scale.hd`): one table of named counters, off
//! unless [`start`] turns it on. The program `hd` counts (`pkg.unified.trace`)
//! and tells its totals at its end, but for the instructions that it ran, which
//! the host reads from its threads. A serial run does the same work in the same
//! order each time, so two input sizes compare without timing noise.
//!
//! Cost: a few adds a command. Memory is the fixed table.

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
}

static ON: AtomicBool = AtomicBool::new(false);
static COUNTS: [AtomicU64; Counter::ALL.len()] = [const { AtomicU64::new(0) }; Counter::ALL.len()];

/// Adds `n` units to `counter` while the signal is on.
pub fn add(counter: Counter, n: u64) {
    if on() {
        COUNTS[counter as usize].fetch_add(n, Ordering::Relaxed);
    }
}

/// Turns the signal on for the rest of the process, from zero.
pub fn start() {
    for count in &COUNTS {
        count.store(0, Ordering::Relaxed);
    }
    ON.store(true, Ordering::Relaxed);
}

/// Whether the signal was started.
#[must_use]
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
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
        add(Counter::StageFuel, 5);
        start();
        assert!(super::on());
        add(Counter::LinkedFunctions, 2);
        add(Counter::LinkedFunctions, 3);
        let all = totals();
        assert_eq!(all.len(), Counter::ALL.len());
        let names: std::collections::BTreeSet<_> = all.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), all.len());
        assert!(all.contains(&("linked_functions", 5)));
        assert!(all.contains(&("stage_fuel", 0)));
    }
}

//! Opt-in counts of the emission's loan queries, for generated scale checks.
//! Off: one global signal check and one thread-local cell read per charge.
//! On: constant work per charge; one optional counter per thread, with no
//! state proportional to program size. Nested measurements restore callers.
use std::cell::Cell;
use std::thread::LocalKey;
thread_local! {
    static SHORT_ROOT_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static LOAN_SOURCE_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the probes of the program's set of counted access sources
/// (`own::pointer::decide`) on this thread: one per access type of an
/// instance whose source body has another instance.
pub fn count_loan_source_probes<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&LOAN_SOURCE_PROBES, run)
}

pub(crate) fn loan_source_probes(n: usize) {
    LOAN_SOURCE_PROBES.with(|work| {
        if let Some(count) = work.get() {
            work.set(Some(count + n as u64));
        }
    });
}

/// Runs `run` with `key` counting from zero, then restores the caller's.
fn measure<R>(key: &'static LocalKey<Cell<Option<u64>>>, run: impl FnOnce() -> R) -> (R, u64) {
    struct Restore(&'static LocalKey<Cell<Option<u64>>>, Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            self.0.with(|work| work.set(self.1));
        }
    }
    let restore = Restore(key, key.with(|work| work.replace(Some(0))));
    let result = run();
    let count = key.with(|work| work.get().unwrap_or(0));
    drop(restore);
    (result, count)
}

fn charge(key: &'static LocalKey<Cell<Option<u64>>>, n: usize) {
    hd_base::work::add(hd_base::work::Counter::UseFacts, n as u64);
    key.with(|work| {
        if let Some(count) = work.get() {
            work.set(Some(count + n as u64));
        }
    });
}

/// Count the instructions the short-loan root search reads to find a
/// local's store ([`crate::own::short`]) on this thread.
pub fn count_short_root_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&SHORT_ROOT_STEPS, run)
}

pub(crate) fn short_root_work(n: usize) {
    charge(&SHORT_ROOT_STEPS, n);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_measurements_restore_the_outer_count_and_disabled_work_is_ignored() {
        short_root_work(20);
        let ((), outer) = count_short_root_work(|| {
            short_root_work(2);
            let ((), inner) = count_short_root_work(|| short_root_work(7));
            assert_eq!(inner, 7);
            short_root_work(3);
        });
        assert_eq!(outer, 5);
        short_root_work(20);
        assert_eq!(count_short_root_work(|| ()).1, 0);
    }
}

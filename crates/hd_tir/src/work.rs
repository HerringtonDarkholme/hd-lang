//! Opt-in counts of the loan decisions' queries, for generated scale checks.
//! Off: one global signal check and one thread-local cell read per charge.
//! On: constant work per charge; one optional counter per thread, with no
//! state proportional to program size. Nested measurements restore callers.
use std::cell::Cell;
use std::thread::LocalKey;
thread_local! {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_measurements_restore_the_outer_count_and_disabled_work_is_ignored() {
        loan_source_probes(20);
        let ((), outer) = count_loan_source_probes(|| {
            loan_source_probes(2);
            let ((), inner) = count_loan_source_probes(|| loan_source_probes(7));
            assert_eq!(inner, 7);
            loan_source_probes(3);
        });
        assert_eq!(outer, 5);
        loan_source_probes(20);
        assert_eq!(count_loan_source_probes(|| ()).1, 0);
    }
}

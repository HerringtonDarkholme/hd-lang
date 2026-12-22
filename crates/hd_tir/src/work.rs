//! Opt-in counts of owned-place verifier queries, for generated scale checks.
//! Off: one global signal check and one thread-local cell read per charge.
//! On: constant work per charge; one optional counter per thread, with no
//! state proportional to program size. Nested measurements restore callers.
use std::cell::Cell;
use std::thread::LocalKey;
thread_local! {
    static EMPTY_PLACES: Cell<Option<u64>> = const { Cell::new(None) };
    static MATCH_READS: Cell<Option<u64>> = const { Cell::new(None) };
    static RETAIN_SCANS: Cell<Option<u64>> = const { Cell::new(None) };
    static FORWARD_USES: Cell<Option<u64>> = const { Cell::new(None) };
    static SHORT_ROOT_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static TAIL_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static FRAME_ENV_STEPS: Cell<Option<u64>> = const { Cell::new(None) };
    static LOAN_SOURCE_PROBES: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Count the frame environments' planning work (`own::frame`, rule 8) on
/// this thread: each instruction its scans read, and each worklist step of
/// the origin solve that decides them.
pub fn count_frame_env_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&FRAME_ENV_STEPS, run)
}

pub(crate) fn frame_env_work(n: usize) {
    charge(&FRAME_ENV_STEPS, n);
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

/// Count the tail-call marks' work (`own::tail`) on this thread: each
/// instruction a census reads, and each step of the walk to the exit.
pub fn count_tail_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&TAIL_STEPS, run)
}

pub(crate) fn tail_work(n: usize) {
    charge(&TAIL_STEPS, n);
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

/// Count actual place candidates and state words examined on this thread.
pub fn count_empty_place_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&EMPTY_PLACES, run)
}

pub(crate) fn empty_place_work(n: usize) {
    charge(&EMPTY_PLACES, n);
}

/// Count the blocks, reads and tour steps of the match-reference read
/// queries ([`crate::own::derive`]'s `MatchReads`) on this thread.
pub fn count_match_read_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&MATCH_READS, run)
}

pub(crate) fn match_read_work(n: usize) {
    charge(&MATCH_READS, n);
}

/// Count the instructions the count-retain planning lists (`own::retains`)
/// on this thread: its per-body use lists, built once, cost one per
/// instruction; a question about one value costs none.
pub fn count_retain_scan_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&RETAIN_SCANS, run)
}

pub(crate) fn retain_scan_work(n: usize) {
    charge(&RETAIN_SCANS, n);
}

/// Count the instructions the copy-forwarding check reads to decide that
/// every use of a local follows its store, plus those indexed per local
/// ([`crate::own::values`]'s `aliases`) on this thread.
pub fn count_forward_use_work<R>(run: impl FnOnce() -> R) -> (R, u64) {
    measure(&FORWARD_USES, run)
}

pub(crate) fn forward_use_work(n: usize) {
    charge(&FORWARD_USES, n);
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
        empty_place_work(20);
        let ((), outer) = count_empty_place_work(|| {
            empty_place_work(2);
            let ((), inner) = count_empty_place_work(|| empty_place_work(7));
            assert_eq!(inner, 7);
            empty_place_work(3);
        });
        assert_eq!(outer, 5);
        empty_place_work(20);
        assert_eq!(count_empty_place_work(|| ()).1, 0);
    }
}

//! What the ported stages (`hd_driver::selfhost`) made on a thread, and what
//! they left to the Rust ones, with the reason of each: a run that judges the
//! stages reads it case by case ([`logged`]), where `HD_WORK`'s counters hold
//! one sum for the process.
//!
//! cost: one thread-local read at each body or unit when no log is taken.

use std::cell::RefCell;

/// The stages' work in one scope.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageLog {
    /// The bodies a stage made that the compiler used.
    pub made: u64,
    pub left: Vec<Left>,
}

/// Something a stage was asked for and left to the Rust stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub stage: &'static str,
    /// The path of the file, unit or body.
    pub item: String,
    pub why: String,
}

thread_local! {
    static LOG: RefCell<Option<StageLog>> = const { RefCell::new(None) };
}

/// Runs `run`, and gives what the stages did on this thread meanwhile. A log
/// being taken around it does not see that work.
pub fn logged<R>(run: impl FnOnce() -> R) -> (R, StageLog) {
    struct Restore(Option<StageLog>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LOG.replace(self.0.take());
        }
    }
    let restore = Restore(LOG.replace(Some(StageLog::default())));
    let result = run();
    let log = LOG.take().unwrap_or_default();
    drop(restore);
    (result, log)
}

/// Notes a body, or a file's tree or a unit's names, that a stage made.
pub fn made() {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log {
            log.made += 1;
        }
    });
}

/// Notes that `stage` has no result for `item`, and why.
pub fn left(stage: &'static str, item: impl FnOnce() -> String, why: &str) {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log {
            log.left.push(Left {
                stage,
                item: item(),
                why: why.to_owned(),
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{left, logged, made};

    #[test]
    fn a_log_holds_the_work_of_its_own_scope() {
        made();
        let ((), outer) = logged(|| {
            made();
            let ((), inner) = logged(|| left("check", || "app.f".to_owned(), "loop"));
            assert_eq!((inner.made, inner.left.len()), (0, 1));
            made();
        });
        assert_eq!((outer.made, outer.left.len()), (2, 0));
    }
}

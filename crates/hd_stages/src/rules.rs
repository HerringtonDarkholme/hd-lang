//! The `run` stage (`selfhost/src/bin/run_stage.hd`): the rules that the host
//! of a running program asks (`crates/hd_run/src/rules.rs`).

use std::sync::{Mutex, PoisonError};

use crate::Front;

/// The instances of the stage that no thread asks now. Nothing stays in one
/// between jobs, so any of them does any job. One that fails is dropped.
///
/// cost: one start of the stage for each thread that asks at once, which the
/// first job of each makes, and one job for each question.
pub struct Rules {
    start: fn() -> Result<Box<dyn Front>, String>,
    idle: Mutex<Vec<Box<dyn Front>>>,
}

impl Rules {
    /// Runs the instances that `start` gives.
    #[must_use]
    pub const fn new(start: fn() -> Result<Box<dyn Front>, String>) -> Rules {
        Rules {
            start,
            idle: Mutex::new(Vec::new()),
        }
    }

    /// The answer to `job` (`selfhost/src/run/jobs.hd`), whose questions `ask`
    /// answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn answer(
        &self,
        job: &[u8],
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let idle = || self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        // The lock is not held while the job runs: it may wait for a disk.
        let taken = idle().pop();
        let mut running = match taken {
            Some(running) => running,
            None => (self.start)()?,
        };
        let given = running.run(job.to_vec(), ask)?;
        idle().push(running);
        let [Some(answer), ..] = given else {
            return Err("the `run` stage gave no answer".to_owned());
        };
        Ok(answer)
    }
}

//! The `driver` stage (`selfhost/src/bin/driver_stage.hd`): what drives a
//! build, finds a build's modules and a text's names, orders and words a run's
//! diagnostics, and says where a linked module's code stands.

use std::sync::{Mutex, PoisonError};

use crate::Front;

/// One instance of the stage, started by the first text and kept for the
/// texts after it. One that fails is dropped, and the next text starts
/// another.
///
/// cost: per text, one job: its bytes in, its columns out. Threads take
/// turns.
pub struct Texts {
    start: fn() -> Result<Box<dyn Front>, String>,
    running: Mutex<Option<Box<dyn Front>>>,
}

impl Texts {
    /// Runs the instance that `start` gives.
    #[must_use]
    pub const fn new(start: fn() -> Result<Box<dyn Front>, String>) -> Texts {
        Texts {
            start,
            running: Mutex::new(None),
        }
    }

    /// The answer to `job`, about a build's modules
    /// (`selfhost/src/modules/job.hd`), whose requests `ask` answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn modules(&self, job: &[u8], ask: hd_base::syntax::Ask<'_>) -> Result<Vec<u8>, String> {
        self.one(job, b'm', ask)
    }

    /// The order and the reports of the diagnostics of `job`
    /// (`selfhost/src/diag/settled.hd`), whose requests `ask` answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn reports(&self, job: &[u8], ask: hd_base::syntax::Ask<'_>) -> Result<Vec<u8>, String> {
        self.one(job, b'r', ask)
    }

    /// Where the code of the linked module of `job` stands in its sources
    /// (`selfhost/src/diag/frames.hd`), whose requests `ask` answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn places(&self, job: &[u8], ask: hd_base::syntax::Ask<'_>) -> Result<Vec<u8>, String> {
        self.one(job, b'p', ask)
    }

    /// Runs a self-contained job of `kind` (`f` frames, `n` function names,
    /// `s` profile names) on the shared `driver` stage.
    ///
    /// # Errors
    /// The stage failed.
    pub fn run_job(&self, kind: u8, job: &[u8]) -> Result<Vec<u8>, String> {
        self.one(job, kind, &mut |_| Vec::new())
    }

    /// The answer to the job `text` of the kind `what`.
    fn one(
        &self,
        text: &[u8],
        what: u8,
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let mut job = Vec::with_capacity(text.len() + 1);
        job.extend_from_slice(text);
        job.push(what);
        let mut slot = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = match slot.take() {
            Some(running) => running,
            None => (self.start)()?,
        };
        let given = running.run(job, ask)?;
        *slot = Some(running);
        let [Some(answer), ..] = given else {
            return Err("the `driver` stage gave no answer".to_owned());
        };
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Front, UnitColumns};

    use super::Texts;

    /// Ends at its first job, as a stage that traps does.
    struct Ends;

    impl Front for Ends {
        fn run(
            &mut self,
            _: Vec<u8>,
            _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        ) -> Result<UnitColumns, String> {
            Err("it ended".to_owned())
        }
    }

    #[test]
    fn a_stage_that_fails_is_dropped() {
        let texts = Texts::new(|| Ok(Box::new(Ends)));
        for _ in 0..2 {
            assert_eq!(
                texts.modules(b"a", &mut |_| Vec::new()).unwrap_err(),
                "it ended"
            );
            assert!(texts.running.lock().unwrap().is_none());
        }
    }
}

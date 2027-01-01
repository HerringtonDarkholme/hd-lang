//! The jobs of the `driver` stage (`selfhost/src/bin/driver_stage.hd`) that are
//! no run of the driver: they word a report or name the code of a module.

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

    /// Runs a self-contained job of `kind` (`l` reports, `u` a summary,
    /// `f` frames, `n` function names, `s` profile names) on the shared `driver` stage.
    ///
    /// # Errors
    /// The stage failed.
    pub fn run_job(&self, kind: u8, job: &[u8]) -> Result<Vec<u8>, String> {
        let job = [job, &[kind]].concat();
        let mut slot = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = match slot.take() {
            Some(running) => running,
            None => (self.start)()?,
        };
        let given = running.run(job, &mut |_| Vec::new())?;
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
            assert_eq!(texts.run_job(b'u', b"a").unwrap_err(), "it ended");
            assert!(texts.running.lock().unwrap().is_none());
        }
    }
}

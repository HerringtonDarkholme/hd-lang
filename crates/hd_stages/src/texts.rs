//! The `lex` stage (`selfhost/src/bin/lex_stage.hd`): what finds a build's
//! modules and a text's names, and what reads documentation
//! ([`crate::examples`]).

use std::sync::{Mutex, PoisonError};

use crate::{Front, UnitColumns};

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

    /// The answer to `job`, one of documentation, whose requests `ask`
    /// answers.
    pub(crate) fn answer(
        &self,
        job: &[u8],
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let [Some(answer), ..] = self.columns(job, b'd', ask)? else {
            return Err("the `lex` stage gave no answer".to_owned());
        };
        Ok(answer)
    }

    /// The answer to `job`, about a build's modules
    /// (`selfhost/src/modules/job.hd`), whose requests `ask` answers.
    ///
    /// # Errors
    /// The stage failed.
    pub fn modules(&self, job: &[u8], ask: hd_syntax::Ask<'_>) -> Result<Vec<u8>, String> {
        let [Some(answer), ..] = self.columns(job, b'm', ask)? else {
            return Err("the `lex` stage gave no modules".to_owned());
        };
        Ok(answer)
    }

    /// The names of `text`, which a REPL session asks.
    ///
    /// # Errors
    /// The stage failed.
    pub fn names(&self, text: &str) -> Result<hd_syntax::Names, String> {
        let [Some(answer), ..] = self.columns(text.as_bytes(), b'n', &mut |_| Vec::new())? else {
            return Err("the `lex` stage gave no names".to_owned());
        };
        let mut answer = crate::fields::Answer::new(&answer);
        Ok(hd_syntax::Names {
            read: answer.texts()?,
            top_level: answer.texts()?,
            functions: answer.texts()?,
        })
    }

    fn columns(
        &self,
        text: &[u8],
        what: u8,
        ask: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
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
        Ok(given)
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
            assert_eq!(texts.names("a").unwrap_err(), "it ended");
            assert!(texts.running.lock().unwrap().is_none());
        }
    }
}

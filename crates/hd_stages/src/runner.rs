//! What `hd` asks of a stage's runner, whichever engine it runs on. The
//! driver (`hd_driver::selfhost`) calls it.

use crate::Program;

/// How many columns a job gives at most: those of a unit's entry.
pub const COLUMNS: usize = 13;

/// What a job gave, by column tag less one.
pub type UnitColumns = [Option<Vec<u8>>; COLUMNS];

/// Runs a ported stage.
pub trait StageRunner: Send + Sync {
    /// Starts an instance of the code stage, whose jobs and answers have the
    /// forms of `selfhost/src/bin/code_stage.hd`.
    fn code(&self) -> Result<Box<dyn Front>, String>;

    /// Starts the front stage for one run of the driver.
    fn front(&self) -> Result<Box<dyn Front>, String>;

    /// Starts an instance of the optimizer's stage for a run of the driver,
    /// whose build `settings` describe (`hd_driver::opt_stage`).
    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String>;

    /// Starts an instance of a tool's `program`, which is no stage of a
    /// build: the formatter, the linter, the lexer of short texts
    /// ([`crate::Texts`]) or the program that words a report.
    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String>;
}

/// One running front stage: an instance that takes jobs, one at a time,
/// until it is dropped, and keeps what they made for the jobs after
/// them.
pub trait Front: Send {
    /// What `job` gives (`syntax KEY`, or a unit's bundle). `serve` answers each request the stage makes, on
    /// this thread, while the job runs.
    ///
    /// # Errors
    /// Why the stage failed, now or in an earlier job: the instance is
    /// gone.
    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String>;
}

/// A tool as a function of its jobs, for a crate below this one
/// (`hd_cache::packed`).
pub type Answering =
    Box<dyn FnMut(Vec<u8>, &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Result<Vec<u8>, String> + Send>;

/// `tool`, whose jobs give one answer each.
pub fn answering(mut tool: Box<dyn Front>) -> Answering {
    Box::new(move |job, serve| {
        let [answer, ..] = tool.run(job, serve)?;
        answer.ok_or_else(|| "the stage gave no answer".to_owned())
    })
}

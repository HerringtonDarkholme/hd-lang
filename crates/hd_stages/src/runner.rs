//! What `hd` asks of a stage's runner, whichever engine it runs on. The
//! driver (`hd_driver::selfhost`) calls it.

use std::sync::Arc;

use hd_syntax::columns::{Columns, Syntax};

use crate::Program;

/// How many columns a unit's job gives: those of a unit's entry, and std's
/// import index (`hd_driver`'s `UnitGoal::Hints`).
pub const COLUMNS: usize = 14;

/// What a unit's job gave, by column tag less one.
pub type UnitColumns = [Option<Vec<u8>>; COLUMNS];

/// Runs a ported stage.
pub trait StageRunner: Send + Sync {
    /// The syntax stage's columns for `source`, or `None` when it
    /// declines the file, or why the stage failed or its columns do not
    /// make a syntax. Each call is a fresh instance.
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String>;

    /// The emit stage's answer to a link's `request`, both in the forms
    /// of `hd_wasm::ported`, or why the stage failed.
    fn emit(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String>;

    /// The link stage's answer to a link's `request`, both in the forms of
    /// `selfhost/src/bin/link_stage.hd`, or why the stage failed.
    fn link(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String>;

    /// Starts the front stage for one run of the driver.
    fn front(&self) -> Result<Box<dyn Front>, String>;

    /// Starts the check stage for one unit: a program of its own, which
    /// takes the unit as a job, as the front stage does.
    fn check(&self) -> Result<Box<dyn Front>, String>;

    /// Starts an instance of the optimizer's stage for a run of the driver,
    /// whose build `settings` describe (`hd_driver::opt_stage`).
    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String>;

    /// Starts an instance of a tool's `program`, which is no stage of a
    /// build, such as the formatter.
    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String>;
}

/// One running front stage: an instance that takes jobs, one at a time,
/// until it is dropped, and keeps what they made for the jobs after
/// them.
pub trait Front: Send {
    /// Runs `job` (`syntax KEY`, or a unit's bundle), whose columns go
    /// into `given`. `serve` answers each request the stage makes, on
    /// this thread, while the job runs.
    ///
    /// # Errors
    /// Why the stage failed, now or in an earlier job: the instance is
    /// gone.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Given, String>;
}

/// Where a front job's columns go.
pub enum Given {
    /// A file's token and tree columns, by `hd_syntax::columns::Tag`.
    Syntax(Box<Columns>),
    /// A unit's columns ([`UnitColumns`]).
    Unit(Box<UnitColumns>),
}

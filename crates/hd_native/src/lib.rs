//! The stages that a build runs as machine code, in the `hd` that users get
//! (`hd_command`'s feature `dist`). `codegen/translate.rs` writes a
//! stage's Wasm module as Rust, and `rustc` compiles it with the rest of `hd`,
//! so it runs faster than Cranelift's code for the module and no user's
//! machine compiles it.
//!
//! An [`Instance`] is one run of a stage's `main`, as
//! `hd_run_wasmtime::Resident` is on Wasmtime: it has its own memory, and its
//! own stack on the thread that has the job. The same fiber as Wasmtime's
//! switches to it.
//!
//! Prior art: Zig's bootstrap and Firefox's `RLBox` run wasm2c's output. As
//! they do, it reserves the addresses that a 32-bit address and its offset
//! reach, so a load needs no bounds check.

use hd_base::Hash128;
use hd_stages::Program;
use hd_stages_code as _;
#[cfg(not(native))]
use wasmtime_internal_fiber as _;

#[cfg(native)]
mod hashes {
    include!(concat!(env!("OUT_DIR"), "/stage_hashes.rs"));
}

#[cfg(native)]
#[allow(unsafe_code)]
mod fault;
#[cfg(native)]
mod instance;
#[cfg(native)]
pub use instance::Instance;

/// What the driver answers a stage's calls with. Each runs on the thread
/// that resumed the instance, on the instance's stack.
pub trait Host: Send {
    /// The length of the answer to `request`, or none for the next job while
    /// there is none, where the instance waits.
    ///
    /// # Errors
    /// Why the request has no answer, which stops the instance.
    fn ask(&mut self, request: &[u8]) -> Result<Option<usize>, String>;

    /// Fills `into`, as long as the last answer, with it.
    ///
    /// # Errors
    /// Why there is none, which stops the instance.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String>;

    /// Takes column `tag` of the running job.
    ///
    /// # Errors
    /// Why the column cannot be taken, which stops the instance.
    fn give(&mut self, tag: u32, column: &[u8]) -> Result<(), String>;
}

/// Whether this build holds the stages: only one that optimizes this crate does
/// (`codegen/main.rs`).
pub const BUILT: bool = cfg!(native);

/// The xxh3-128 hash of the Wasm module `program` was translated from, or
/// `None` when this build does not hold built-in machine code for `program`.
#[must_use]
pub fn hash(program: Program) -> Option<Hash128> {
    #[cfg(native)]
    return Made::of(program).map(hashes::stage_hash);
    #[cfg(not(native))]
    {
        let _ = program;
        None
    }
}

/// Whether this build holds built-in machine code for `program` compiled from
/// the exact module with digest `expected`. cost: O(1).
#[must_use]
pub fn holds(program: Program, expected: Hash128) -> bool {
    hash(program) == Some(expected)
}

/// A stage that has machine code: each that a build runs.
#[derive(Clone, Copy)]
enum Made {
    Front,
    Opt,
    Code,
    HostAbi,
    Cache,
}

impl Made {
    /// `program`'s, if it has some. Every build compiles this, so a program
    /// that comes or goes shows here, and not first in a release.
    fn of(program: Program) -> Option<Made> {
        match program {
            Program::Front => Some(Made::Front),
            Program::Opt => Some(Made::Opt),
            Program::Code => Some(Made::Code),
            Program::HostAbi => Some(Made::HostAbi),
            Program::Cache => Some(Made::Cache),
            // Each runs for a command or a test of its own.
            Program::Durable
            | Program::Lex
            | Program::Diag
            | Program::Edit
            | Program::Packages
            | Program::AbiModel
            | Program::TirView
            | Program::Cases
            | Program::Conformance
            | Program::Hd => None,
        }
    }
}

/// The instance of a build without the stages: there is none.
#[cfg(not(native))]
pub enum Instance {}

#[cfg(not(native))]
impl Instance {
    /// None: this build runs the module of every program.
    #[must_use]
    pub fn new(
        program: Program,
        _expected: Hash128,
        _: Box<dyn Host>,
    ) -> Option<Result<Instance, String>> {
        Made::of(program).and(None)
    }

    /// # Errors
    /// Never called.
    pub fn resume(&mut self) -> Result<bool, String> {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::{Made, Program};

    /// `cargo install` makes an image of each program that this crate leaves
    /// out, by the list of `hd_stages`.
    #[test]
    fn the_translated_programs_are_those_listed() {
        for program in Program::RUN {
            let listed = Program::TRANSLATED.contains(&program);
            assert_eq!(Made::of(program).is_some(), listed, "{program:?}");
        }
    }
}

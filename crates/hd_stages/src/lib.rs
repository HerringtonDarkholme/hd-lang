//! The compiler's stages written in hd (`selfhost/`), as portable Wasm
//! modules that the last release built (`scripts/build-stages.sh`). They are
//! bytes of the program that runs them, as the Node host is, so `cargo
//! install`, a test binary and a shipped `hd` find them alike.
//!
//! `hd_stages_wasmtime` runs them in process, as the shipped `hd` does.
//! [`node`] runs them in a Node process: `hd_command`'s builds without
//! Wasmtime use it, and tests, by `hd_testkit`.
//!
//! Prior art: rustc and Go build themselves with an earlier release of
//! themselves; hd does so for the stages only, since Rust builds the rest.

pub mod columns;
#[cfg(feature = "node")]
pub mod durable;
#[cfg(feature = "testing")]
pub mod examples;
pub mod fields;
pub mod host_abi;
#[cfg(feature = "node")]
pub mod node;
mod rules;
mod runner;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;

// For its modules, which `build.rs` embeds.
use hd_stages_code as _;

pub use rules::Rules;
pub use runner::{COLUMNS, Front, StageRunner, UnitColumns};
pub use texts::Texts;

/// A program of the package that runs selected stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The parser, the resolver and the checker, an instance per run.
    Front,
    /// The optimizer's stage, an instance per thread that cleans bodies.
    Opt,
    /// The emitter and the linker, an instance per request of a link.
    Code,
    /// What reads and lists the packages of Rust tests, which have no program
    /// `hd` to do it ([`testing`]).
    Packages,
    /// What finds a build's modules and reads names and documentation, an
    /// instance per process ([`Texts`]).
    Lex,
    /// The words of a command's report, and its fixes, an instance per
    /// command.
    Diag,
    /// The program that does the page's editor's jobs for the tests of
    /// `hd_web` ([`testing`]).
    Edit,
    /// The host bindings' generators, an instance per command that writes
    /// one. No stage of a build either.
    HostAbi,
    /// The rules that the host of a running program asks, an instance per
    /// thread that asks at once ([`Rules`]).
    Run,
    /// One command's use of the compile cache, an instance per command
    /// (`crates/hd_command/src/kept.rs`).
    Cache,
    /// The engine of a durable run, an instance per run ([`durable`]). No
    /// stage of a build.
    Durable,
    /// The program that writes the ABI model's files, which only
    /// `hd_host_abi`'s test runs.
    AbiModel,
    /// The program that prints a body for the tests' `tir` and `own` views
    /// ([`testing`]).
    TirView,
    /// The runner of the stage cases, an instance per case ([`testing`]).
    Cases,
    /// The runner of the conformance suite, an instance per case
    /// ([`testing`]).
    Conformance,
    /// The program `hd`, which `hd` starts for the commands that it has. It
    /// is no stage: the ordinary runner runs it, with std's traits
    /// (`crates/hd_command/src/launcher.rs`).
    Hd,
}

impl Program {
    /// The programs that a command may run: all but those for tests.
    pub const RUN: [Program; 10] = [
        Program::Cache,
        Program::Code,
        Program::Diag,
        Program::Durable,
        Program::Front,
        Program::Hd,
        Program::HostAbi,
        Program::Lex,
        Program::Opt,
        Program::Run,
    ];

    /// Those of [`Self::RUN`] that a shipped `hd` has as its own machine code
    /// (`hd_native`).
    pub const TRANSLATED: [Program; 6] = [
        Program::Cache,
        Program::Code,
        Program::Front,
        Program::HostAbi,
        Program::Opt,
        Program::Run,
    ];

    /// The key of the image that the engine of key `engine` makes of `module`,
    /// that of this program, and the image's file name in any folder that holds
    /// it.
    ///
    /// cost: one hash of the module.
    #[must_use]
    pub fn image(self, engine: hd_base::Hash128, module: &[u8]) -> (hd_base::Hash128, String) {
        let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
        key.hash(engine);
        key.hash(hd_base::hash128(module));
        let key = key.finish();
        (key, format!("{}-{:032x}.cwasm", self.name(), key.0))
    }

    /// The name in `selfhost/`: `src/bin/<name>_stage.hd`, or
    /// `src/bin/hd.hd`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Program::Front => "front",
            Program::Opt => "opt",
            Program::Code => "code",
            Program::Packages => "packages",
            Program::Lex => "lex",
            Program::Diag => "diag",
            Program::Edit => "edit",
            Program::HostAbi => "host_abi",
            Program::Run => "run",
            Program::Cache => "cache",
            Program::Durable => "durable",
            Program::AbiModel => "abi_model",
            Program::TirView => "tir_view",
            Program::Cases => "cases",
            Program::Conformance => "conformance",
            Program::Hd => "hd",
        }
    }

    /// The program's module where every build of `hd` holds it
    /// (`selfhost/STAGES`).
    #[must_use]
    pub fn embedded(self) -> Option<&'static [u8]> {
        match self {
            Program::Front => Some(FRONT),
            Program::Opt => Some(OPT),
            Program::Code => Some(CODE),
            Program::Lex => Some(LEX),
            Program::Diag => Some(DIAG),
            Program::HostAbi => Some(HOST_ABI),
            Program::Run => Some(RUN),
            Program::Cache => Some(CACHE),
            Program::Durable => Some(DURABLE),
            Program::Hd => Some(HD),
            Program::AbiModel
            | Program::TirView
            | Program::Cases
            | Program::Conformance
            | Program::Edit
            | Program::Packages => None,
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/stages.rs"));

#[cfg(test)]
mod tests {
    #[test]
    fn every_stage_is_a_module() {
        for (name, stage) in super::ALL {
            assert!(stage.starts_with(b"\0asm"), "{name}");
        }
    }
}

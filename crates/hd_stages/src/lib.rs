//! The compiler's stages written in hd (`selfhost/`), as portable Wasm
//! modules that the last release built (`scripts/build-stages.sh`). They are
//! bytes of the program that runs them, as the Node host is, so `cargo
//! install`, a test binary and a shipped `hd` find them alike.
//!
//! [`node`] runs them in a Node process: `hd_command`'s builds without
//! Wasmtime use it, and tests, by `hd_testkit`.
//!
//! Prior art: rustc and Go build themselves with an earlier release of
//! themselves; hd does so for the stages only, since Rust builds the rest.

pub mod columns;
pub mod fields;
pub mod host_abi;
#[cfg(feature = "node")]
pub mod node;
mod runner;
#[cfg(feature = "testing")]
pub mod testing;
mod texts;

pub use runner::{COLUMNS, Front, Given, StageRunner, UnitColumns};
pub use texts::Texts;

/// A program of the package that runs selected stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// The syntax stage alone, an instance per file.
    Syntax,
    /// The parser, the resolver and the checker, an instance per run.
    Front,
    /// The check stage alone, an instance per unit.
    Check,
    /// The optimizer's stage, an instance per thread that cleans bodies.
    Opt,
    /// The emit stage, an instance per link.
    Emit,
    /// The formatter, an instance per command. No
    /// stage of a build, so `HD_SELFHOST` does not name it.
    Format,
    /// The lexer for texts outside a file's parse, an instance per process
    /// ([`Texts`]). No stage of a build either.
    Lex,
    /// What `hd` does with `hd.toml`, `hd.sum` and the version cache, an
    /// instance per command that needs one. No stage of a build either.
    Packages,
    /// The words of a command's report, and its fixes, an instance per
    /// command, as the formatter.
    Diag,
    /// The documentation, an instance per command. No stage of a build.
    Doc,
    /// The host bindings' generators, an instance per command that writes
    /// one. No stage of a build either.
    HostAbi,
    /// The program that writes the ABI model's files, which only
    /// `hd_host_abi`'s test runs.
    AbiModel,
}

impl Program {
    /// The name in `selfhost/`: `src/bin/<name>_stage.hd`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Program::Syntax => "syntax",
            Program::Front => "front",
            Program::Check => "check",
            Program::Opt => "opt",
            Program::Emit => "emit",
            Program::Format => "fmt",
            Program::Lex => "lex",
            Program::Packages => "packages",
            Program::Diag => "diag",
            Program::Doc => "doc",
            Program::HostAbi => "host_abi",
            Program::AbiModel => "abi_model",
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/stages.rs"));

/// The stages that every build of a program runs, since no Rust does their
/// work, each with its module.
pub const ALONE: &[(Program, &[u8])] = &[(Program::Syntax, SYNTAX), (Program::Opt, OPT)];

#[cfg(test)]
mod tests {
    #[test]
    fn every_stage_is_a_module() {
        for (name, stage) in super::ALL {
            assert!(stage.starts_with(b"\0asm"), "{name}");
        }
    }
}

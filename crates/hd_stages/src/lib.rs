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
#[cfg(feature = "node")]
pub mod node;
mod runner;
#[cfg(feature = "testing")]
pub mod testing;

pub use runner::{COLUMNS, Front, Given, StageRunner, UnitColumns};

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
    /// The linker, an instance per link.
    Link,
    /// The formatter, an instance per command. No
    /// stage of a build, so `HD_SELFHOST` does not name it.
    Format,
    /// The words of a command's report, and its fixes, an instance per
    /// command, as the formatter.
    Diag,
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
            Program::Link => "link",
            Program::Format => "fmt",
            Program::Diag => "diag",
        }
    }

    /// The program's module where every build of `hd` holds it
    /// (`selfhost/STAGES`).
    #[must_use]
    pub fn embedded(self) -> Option<Stage> {
        match self {
            Program::Syntax => Some(SYNTAX),
            Program::Emit => Some(EMIT),
            Program::Link => Some(LINK),
            Program::Format => Some(FMT),
            Program::Diag => Some(DIAG),
            Program::Front | Program::Check | Program::Opt => None,
        }
    }
}

/// A stage's module, or how to get it when this build has none.
pub type Stage = Result<&'static [u8], &'static str>;

include!(concat!(env!("OUT_DIR"), "/stages.rs"));

#[cfg(test)]
mod tests {
    /// CI builds every stage; elsewhere a build may have none yet.
    #[test]
    fn a_stage_is_a_module_or_says_how_to_get_one() {
        for (name, stage) in super::ALL {
            match stage {
                Ok(module) => assert!(module.starts_with(b"\0asm"), "{name}"),
                Err(why) => assert!(why.contains("scripts/build-stages.sh"), "{name}: {why}"),
            }
        }
    }
}

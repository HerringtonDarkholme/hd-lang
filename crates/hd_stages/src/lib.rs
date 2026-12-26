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
pub mod examples;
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
    /// The parser, the resolver and the checker, an instance per run.
    Front,
    /// The parser alone, an instance per text, which only tests run
    /// ([`testing`]).
    Syntax,
    /// The optimizer's stage, an instance per thread that cleans bodies.
    Opt,
    /// The emitter and the linker, an instance per request of a link.
    Code,
    /// What `hd` does with `hd.toml`, `hd.sum` and the version cache, an
    /// instance per command that needs one. No stage of a build, so
    /// `HD_SELFHOST` does not name it.
    Packages,
    /// The lexer for texts outside a file's parse, an instance per process
    /// ([`Texts`]). No stage of a build either.
    Lex,
    /// The linter, an instance per command.
    Lint,
    /// The words of a command's report, and its fixes, an instance per
    /// command.
    Diag,
    /// The documentation, an instance per command. No stage of a build.
    Doc,
    /// The language server and the REPL's rules, an instance per session. No
    /// stage of a build.
    Lsp,
    /// The host bindings' generators, an instance per command that writes
    /// one. No stage of a build either.
    HostAbi,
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
    pub const RUN: [Program; 11] = [
        Program::Code,
        Program::Diag,
        Program::Doc,
        Program::Front,
        Program::Hd,
        Program::HostAbi,
        Program::Lex,
        Program::Lint,
        Program::Lsp,
        Program::Opt,
        Program::Packages,
    ];

    /// Those of [`Self::RUN`] that a shipped `hd` has as its own machine code
    /// (`hd_native`).
    pub const TRANSLATED: [Program; 5] = [
        Program::Code,
        Program::Front,
        Program::HostAbi,
        Program::Opt,
        Program::Packages,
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
        (key, self.image_file(key))
    }

    /// The file name of this program's image of key `key`.
    #[must_use]
    pub fn image_file(self, key: hd_base::Hash128) -> String {
        format!("{}-{:032x}.cwasm", self.name(), key.0)
    }

    /// The name in `selfhost/`: `src/bin/<name>_stage.hd`, or
    /// `src/bin/hd.hd`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Program::Syntax => "syntax",
            Program::Front => "front",
            Program::Opt => "opt",
            Program::Code => "code",
            Program::Packages => "packages",
            Program::Lex => "lex",
            Program::Lint => "lint",
            Program::Diag => "diag",
            Program::Doc => "doc",
            Program::Lsp => "lsp",
            Program::HostAbi => "host_abi",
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
            Program::Syntax => Some(SYNTAX),
            Program::Front => Some(FRONT),
            Program::Opt => Some(OPT),
            Program::Code => Some(CODE),
            Program::Packages => Some(PACKAGES),
            Program::Lex => Some(LEX),
            Program::Lint => Some(LINT),
            Program::Diag => Some(DIAG),
            Program::Doc => Some(DOC),
            Program::Lsp => Some(LSP),
            Program::HostAbi => Some(HOST_ABI),
            Program::Hd => Some(HD),
            Program::AbiModel | Program::TirView | Program::Cases | Program::Conformance => None,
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

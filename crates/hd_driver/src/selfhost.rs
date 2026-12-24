//! Ported stages (#3389, the stage-by-stage port of #3384): a compiler
//! stage written in hd, run in place of the Rust stage it replaces.
//!
//! The driver calls a stage by name through a [`StageRunner`], which the
//! client supplies (`hd_command` runs a release image on Wasmtime; the
//! browser compiler supplies none). Input and output are stage frames
//! (`hd_syntax::frame`): the Rust stage's own columns, flat, so the
//! output becomes the same `TokenBuf`, `GreenTree` and diagnostics with
//! one copy per column, and the next Rust stage reads them unchanged.
//!
//! The selection is process-wide, as swapping the compiler binary would
//! be: [`install`] runs once, before any run, and its stages' keys join
//! the compiler's identity in every toolchain key ([`identity`]), so
//! results a Rust stage produced are never read back as a ported one's,
//! and the other way round. The stage itself is built by the Rust stages,
//! before the install, as a bootstrap's stage 0 builds its stage 1.
//!
//! The syntax stage is called where the pipeline lexes a module: its
//! skim's lex and its parse's ([`syntax`]). A stage hands back the
//! columns it built and the Rust stages build the rest: when its frame
//! holds the tree, no Rust parser runs; when it holds tokens only, as a
//! ported lexer's does, the Rust parser reads them; when it holds none,
//! the stage declined the file and the Rust lexer and parser take it, so
//! a stage can be ported, and switched on, one part at a time. Tools that lex text outside
//! the pipeline (import hints, docs, the language server) keep the Rust
//! stage until the Rust stage is deleted.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_base::work::Counter;
use hd_syntax::frame::{self, Syntax};

/// A stage that can run ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// `hd_syntax`: source bytes in; token columns, and the tree's when it
    /// parses, out.
    Syntax,
}

impl Ported {
    pub const ALL: [Ported; 1] = [Ported::Syntax];

    /// The name `HD_SELFHOST` and the `selfhost/` package use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Syntax => "syntax",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Ported> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// Runs a ported stage: its input frame in, its output frame out, or why
/// the stage failed.
pub trait StageRunner: Send + Sync {
    fn call(&self, stage: Ported, input: Vec<u8>) -> Result<Vec<u8>, String>;
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    syntax: bool,
    identity: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// Selects `stages` for the rest of the process, each with the key of its
/// build (its image's input hash), run by `runner`. Refused when stages
/// are already installed.
pub fn install(runner: Arc<dyn StageRunner>, stages: &[(Ported, Hash128)]) -> Result<(), String> {
    let identity = stages
        .iter()
        .fold(String::from("selfhost"), |mut id, (stage, key)| {
            let _ = write!(id, " {}={:032x}", stage.name(), key.0);
            id
        });
    let installed = Installed {
        runner,
        syntax: stages.iter().any(|(s, _)| *s == Ported::Syntax),
        identity,
    };
    INSTALLED
        .set(installed)
        .map_err(|_| "ported stages are already selected for this process".to_owned())
}

/// The ported stages' part of the compiler's identity, when any runs.
pub(crate) fn identity() -> Option<&'static str> {
    INSTALLED.get().map(|i| i.identity.as_str())
}

/// The syntax stage's output for module text `text`, of file `path`:
/// the ported stage's when it is selected, else the Rust lexer's, which
/// the Rust parser completes ([`Syntax::into_parse`]). A ported stage
/// that declines the file (a frame with no column) hands it to the Rust
/// stage; `HD_WORK`'s `stage_calls` and `stage_declined` count both.
///
/// # Errors
/// A ported stage that fails, or returns a frame that does not decode,
/// is a compiler bug, as a panic in the Rust stage is: the caller records
/// the stop at [`Stage::Parse`] (`report_stop`), and no Rust stage stands
/// in for it, which would hide the bug.
pub(crate) fn syntax(text: &str, path: &str) -> Result<Syntax, NotImplemented> {
    let rust = || Syntax::lexed(hd_syntax::lex(text.as_bytes()));
    let Some(installed) = INSTALLED.get().filter(|i| i.syntax) else {
        return Ok(rust());
    };
    let ported = call_syntax(&*installed.runner, text).map_err(|why| {
        NotImplemented::bug(
            Stage::Parse,
            format!("the ported `syntax` stage failed on {path}: {why}"),
        )
    })?;
    hd_base::work::add(Counter::StageCalls, 1);
    Ok(ported.unwrap_or_else(|| {
        hd_base::work::add(Counter::StageDeclined, 1);
        rust()
    }))
}

/// One call of the syntax stage on `text` through `runner`: its columns,
/// or `None` when it declines the file. cost: the stage's, plus
/// O(text + output frame) copies.
pub fn call_syntax(runner: &dyn StageRunner, text: &str) -> Result<Option<Syntax>, String> {
    let output = runner.call(Ported::Syntax, frame::encode_source(text.as_bytes()))?;
    frame::decode(&output, text.as_bytes()).map_err(|e| e.0)
}

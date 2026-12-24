//! Ported stages (#3389, the stage-by-stage port of #3384): a compiler
//! stage written in hd, run in place of the Rust stage it replaces.
//!
//! The driver calls a stage through a [`StageRunner`], which the client
//! supplies (`hd_command` runs a release image on Wasmtime; the browser
//! compiler supplies none). The stage reads its input and gives its
//! output through its package host trait, which the runner provides: the
//! source in, and the Rust stage's own columns out (`hd_syntax::columns`),
//! each lent for one call, so the output becomes the same `TokenBuf`,
//! `GreenTree` and diagnostics with one copy per column, and the next
//! Rust stage reads them unchanged.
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
//! columns it built and the Rust stages build the rest: when it gives
//! the tree, no Rust parser runs; when it gives tokens only, as a ported
//! lexer does, the Rust parser reads them; when it gives none,
//! the stage declined the file and the Rust lexer and parser take it, so
//! a stage can be ported, and switched on, one part at a time. Tools that lex text outside
//! the pipeline (import hints, docs, the language server) keep the Rust
//! stage until the Rust stage is deleted.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_base::work::Counter;
use hd_syntax::columns::Syntax;

pub use crate::unit_stage::{COLUMNS as UNIT_COLUMNS, UnitEntry};

/// A stage that can run ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// `hd_syntax`: source bytes in; token columns, and the tree's when it
    /// parses, out.
    Syntax,
    /// `hd_resolve::build_unit`: a unit's modules and its dependencies'
    /// interfaces in; the unit's interface entry out.
    Resolve,
    /// `hd_check::check_fn`: a unit, as the resolve stage reads it, in;
    /// the finished TIR of the function bodies it checked out.
    Check,
}

impl Ported {
    pub const ALL: [Ported; 3] = [Ported::Syntax, Ported::Resolve, Ported::Check];

    /// The name `HD_SELFHOST` and the `selfhost/` package use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Syntax => "syntax",
            Ported::Resolve => "resolve",
            Ported::Check => "check",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Ported> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

/// Runs a ported stage.
pub trait StageRunner: Send + Sync {
    /// The syntax stage's columns for `source`, or `None` when it
    /// declines the file, or why the stage failed or its columns do not
    /// make a syntax.
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String>;

    /// The resolve stage's interface entry of one unit, or `None` when it
    /// declines the unit, or why the stage failed. `serve` answers each
    /// request the stage makes, on this thread, while the stage runs.
    fn resolve(&self, serve: &mut dyn FnMut(&str) -> Vec<u8>) -> Result<Option<UnitEntry>, String>;

    /// The check stage's bodies of one unit ([`crate::unit_stage::bodies`]
    /// reads them), or why the stage failed. `serve` is
    /// [`StageRunner::resolve`]'s.
    fn check(&self, serve: &mut dyn FnMut(&str) -> Vec<u8>) -> Result<Vec<u8>, String>;
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    syntax: bool,
    resolve: bool,
    check: bool,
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
        resolve: stages.iter().any(|(s, _)| *s == Ported::Resolve),
        check: stages.iter().any(|(s, _)| *s == Ported::Check),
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
/// that declines the file (it gives no column) hands it to the Rust
/// stage; `HD_WORK`'s `stage_calls` and `stage_declined` count both.
///
/// # Errors
/// A ported stage that fails, or gives columns that do not make a
/// syntax, is a compiler bug, as a panic in the Rust stage is: the caller records
/// the stop at [`Stage::Parse`] (`report_stop`), and no Rust stage stands
/// in for it, which would hide the bug.
pub(crate) fn syntax(text: &Arc<str>, path: &str) -> Result<Syntax, NotImplemented> {
    let rust = || Syntax::lexed(hd_syntax::lex(text.as_bytes()));
    let Some(installed) = INSTALLED.get().filter(|i| i.syntax) else {
        return Ok(rust());
    };
    let ported = installed.runner.syntax(text).map_err(|why| {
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

/// The ported resolve stage's interface entry of the unit at `path`, or
/// `None` when no such stage is selected or it declines the unit, which
/// the Rust stage then resolves; `HD_WORK` counts both as for [`syntax`].
///
/// # Errors
/// As [`syntax`]'s.
pub(crate) fn resolve(
    path: &str,
    serve: &mut dyn FnMut(&str) -> Vec<u8>,
) -> Result<Option<UnitEntry>, NotImplemented> {
    let Some(installed) = INSTALLED.get().filter(|i| i.resolve) else {
        return Ok(None);
    };
    let entry = installed
        .runner
        .resolve(serve)
        .map_err(|why| resolve_bug(path, &why))?;
    hd_base::work::add(Counter::StageCalls, 1);
    if entry.is_none() {
        hd_base::work::add(Counter::StageDeclined, 1);
    }
    Ok(entry)
}

/// The bodies the ported check stage gives of the unit at `path`, one
/// table for each of its `modules` modules, or `None` when no such stage
/// is selected. The Rust checker takes every body a table leaves out;
/// `HD_WORK`'s `stage_bodies` counts those the stage gave.
///
/// # Errors
/// As [`syntax`]'s.
pub(crate) fn check(
    path: &str,
    modules: usize,
    serve: &mut dyn FnMut(&str) -> Vec<u8>,
) -> Result<Option<Vec<hd_check::ported::Ported>>, NotImplemented> {
    let Some(installed) = INSTALLED.get().filter(|i| i.check) else {
        return Ok(None);
    };
    hd_base::work::add(Counter::StageCalls, 1);
    let given = installed.runner.check(serve).and_then(|bytes| {
        crate::unit_stage::bodies(&bytes, modules).ok_or_else(|| "its bodies do not read".into())
    });
    given.map(Some).map_err(|why| {
        NotImplemented::bug(
            Stage::Body,
            format!("the ported `check` stage failed on unit {path}: {why}"),
        )
    })
}

/// The stop of a resolve stage that failed on the unit at `path`.
pub(crate) fn resolve_bug(path: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::UnitIface,
        format!("the ported `resolve` stage failed on unit {path}: {why}"),
    )
}

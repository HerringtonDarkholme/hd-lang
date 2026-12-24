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
use hd_base::SliceSort as _;
use hd_base::work::Counter;
use hd_syntax::columns::Syntax;

/// A stage that can run ported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// `hd_syntax`: source bytes in; token columns, and the tree's when it
    /// parses, out.
    Syntax,
    /// `hd_wasm`'s emission: a link's request in (`hd_wasm::ported`),
    /// stored units out, one per instance it does not refuse.
    Emit,
}

impl Ported {
    pub const ALL: [Ported; 2] = [Ported::Syntax, Ported::Emit];

    /// The name `HD_SELFHOST` and the `selfhost/` package use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Syntax => "syntax",
            Ported::Emit => "emit",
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
    /// The emit stage's answer to a link's `request`, both in the forms
    /// of `hd_wasm::ported`, or why the stage failed.
    fn emit(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String>;
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    syntax: bool,
    emit: bool,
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
        emit: stages.iter().any(|(s, _)| *s == Ported::Emit),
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

/// The emitter a link of this run asks for its units
/// ([`hd_wasm::ported`]): the ported emit stage, where it is selected, and
/// the self-host harness's recorder. It holds the run's tables, which
/// write a request and read an answer.
///
/// A unit the stage refuses is the Rust emitter's to make; `HD_WORK`'s
/// `stage_units` and `stage_declined` count both, and `HD_TRACE`'s
/// `phase` line of the call names the first reasons.
pub(crate) struct Emit<'a> {
    pub(crate) pool: &'a hd_types::InternPool,
    pub(crate) paths: &'a hd_intern::PathTable,
    pub(crate) syms: &'a hd_intern::ShardedInterner,
}

/// How many of a link's refusal reasons its trace line names.
const REASONS: usize = 8;

impl hd_wasm::ported::Emitter for Emit<'_> {
    fn emits(&self) -> bool {
        INSTALLED.get().is_some_and(|i| i.emit)
    }

    fn emit(
        &self,
        link: &hd_wasm::ported::Link<'_>,
    ) -> hd_base::StageResult<Vec<Option<hd_wasm::ported::Unit>>> {
        // ruled out: a call with no stage; `emits` was asked first.
        let Some(installed) = INSTALLED.get() else {
            return Ok(vec![None; link.len()]);
        };
        let request: Arc<[u8]> = link.encode(self.pool, self.paths, self.syms)?.into();
        let answer = installed.runner.emit(&request).map_err(|why| {
            NotImplemented::bug(
                Stage::Emit,
                format!("the ported `emit` stage failed: {why}"),
            )
        })?;
        let units =
            hd_wasm::ported::read_units(&answer, link.len(), self.pool, self.paths, self.syms)?;
        let mut refused = std::collections::BTreeMap::<String, usize>::new();
        let units: Vec<_> = units
            .into_iter()
            .map(|unit| {
                unit.map_err(|why| *refused.entry(why).or_default() += 1)
                    .ok()
            })
            .collect();
        let declined: usize = refused.values().sum();
        hd_base::work::add(Counter::StageCalls, 1);
        hd_base::work::add(Counter::StageDeclined, declined as u64);
        hd_base::work::add(Counter::StageUnits, (units.len() - declined) as u64);
        drop(hd_base::trace::span("phase", || {
            let mut most: Vec<_> = refused.iter().collect();
            most.sort_stable_by_key(|(reason, n)| (std::cmp::Reverse(**n), reason.as_str()));
            let mut text = format!(
                "selfhost emit: {} of {} units",
                units.len() - declined,
                units.len()
            );
            for (reason, n) in most.into_iter().take(REASONS) {
                let _ = write!(text, "; {n} {reason}");
            }
            text
        }));
        Ok(units)
    }

    #[cfg(feature = "testing")]
    fn records(&self) -> bool {
        hd_layout::replay::recording()
    }

    #[cfg(feature = "testing")]
    fn record(&self, link: &hd_wasm::ported::Link<'_>, units: &[Option<hd_wasm::ported::Unit>]) {
        let (Ok(request), Some(units)) = (
            link.encode(self.pool, self.paths, self.syms),
            hd_wasm::ported::write_units(units, self.pool, self.paths, self.syms),
        ) else {
            return;
        };
        recorded::PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(recorded::Emitted {
                request,
                units,
                names: link.names().collect::<Vec<_>>().join("\n"),
            });
    }
}

/// The links the harness recorded, each its request and the Rust
/// emitter's units, until the driver joins it to the link's layouts.
#[cfg(feature = "testing")]
pub(crate) mod recorded {
    use std::sync::Mutex;

    pub(crate) static PENDING: Mutex<Vec<Emitted>> = Mutex::new(Vec::new());

    /// What one link asked the port for, and Rust's answer.
    pub(crate) struct Emitted {
        pub(crate) request: Vec<u8>,
        pub(crate) units: Vec<u8>,
        /// The units' names, a line each, for the harness's reports.
        pub(crate) names: String,
    }

    /// One link's recording: its layouts, its request, its units and their
    /// names, each after its length.
    pub(crate) fn join(layouts: &[u8]) -> Option<Vec<u8>> {
        let made = PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop()?;
        let mut w = hd_base::wire::Writer::default();
        w.blob(layouts);
        w.blob(&made.request);
        w.blob(&made.units);
        w.str(&made.names);
        Some(w.bytes)
    }
}

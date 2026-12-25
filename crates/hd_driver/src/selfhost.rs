//! Ported stages (#3389, the stage-by-stage port of #3384): a compiler
//! stage written in hd, run in place of the Rust stage it replaces. The
//! parser and the resolver are the only ones there are.
//!
//! The driver calls a stage through a [`StageRunner`], which the client
//! supplies (`hd_command`'s runs a release image on Wasmtime or a module on
//! Node; the page runs a module beside the compiler's). The stage reads its input and gives its
//! output through its package host trait, which the runner provides: the
//! source in, and the compiler's own columns out (`hd_syntax::columns`),
//! each lent for one call, so the output becomes a `TokenBuf`, a
//! `GreenTree` and diagnostics with one copy per column, and the next
//! Rust stage reads them unchanged.
//!
//! The selection is process-wide, as swapping the compiler binary would
//! be: [`install`] runs once, before any run, and its stages' keys join
//! the compiler's identity in every toolchain key ([`identity`]), so
//! results a Rust stage produced are never read back as a ported one's,
//! and the other way round. The last release built the front stage, and
//! that one resolves the others while this compiler builds them
//! ([`install_first`]), as a bootstrap's stage 0 builds its stage 1.
//!
//! The front stage always runs: one instance that lives for a run of the
//! driver ([`Session`]) and holds the parser, the resolver and the checker.
//! A unit is resolved from the trees that instance parsed, and from the
//! interfaces it built, so neither crosses back into hd. What crosses out
//! is what the Rust stages after it read, once: a file's columns, a unit's
//! interface entry and a module's items and scopes.
//!
//! A stage of [`Ported`] declines what it has no result for, and its Rust
//! version takes it, so a stage can be ported, and switched on, one part at
//! a time. Tools that parse text outside the pipeline (import hints, docs,
//! the language server) call `hd_syntax::parse`, which runs the front stage
//! too.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use hd_base::Hash128;
use hd_base::SliceSort as _;
use hd_base::work::Counter;
use hd_iface::iface::Names;
use hd_syntax::columns::{Columns, Syntax};

use crate::unit_stage::file_key;

pub use crate::unit_stage::UnitEntry;
pub use hd_stages::{Front, Given, StageRunner, UnitColumns};

/// A stage that is written in hd and still has a Rust version, which takes
/// what the hd one declines. The parser and the resolver have none: the
/// front stage always runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// `hd_check::check_fn`, a job of the front stage: the finished TIR of
    /// the function bodies it checked.
    Check,
    /// `hd_opt::cleanup`: an instance's body, or an inlined copy, in; the
    /// body its passes make out.
    Opt,
    /// `hd_wasm`'s emission: a link's request in (`hd_wasm::ported`),
    /// stored units out, one per instance it does not refuse.
    Emit,
}

impl Ported {
    pub const ALL: [Ported; 3] = [Ported::Check, Ported::Opt, Ported::Emit];

    /// The name `HD_SELFHOST` uses.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Check => "check",
            Ported::Opt => "opt",
            Ported::Emit => "emit",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Ported> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    check: bool,
    opt: bool,
    emit: bool,
    identity: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// What runs until [`INSTALLED`] is set ([`install_first`]).
static FIRST: OnceLock<Installed> = OnceLock::new();

/// Runs the front stage of key `front` for the rest of the process, and
/// `stages`, each with the key of its build (its image's input hash), by
/// `runner`. Refused when stages are already installed.
pub fn install(
    runner: Arc<dyn StageRunner>,
    front: Hash128,
    stages: &[(Ported, Hash128)],
) -> Result<(), String> {
    INSTALLED
        .set(installs(runner, front, stages))
        .map_err(|_| "ported stages are already selected for this process".to_owned())?;
    install_syntax();
    Ok(())
}

/// Runs the front stage of key `front` until [`install`]: it parses and
/// resolves the programs of the other stages that `hd` builds, and each
/// one's key holds this one's ([`identity`]).
///
/// # Errors
/// Stages are already selected.
pub fn install_first(runner: Arc<dyn StageRunner>, front: Hash128) -> Result<(), String> {
    let first = installs(runner, front, &[]);
    if INSTALLED.get().is_some() || FIRST.set(first).is_err() {
        return Err("ported stages are already selected for this process".to_owned());
    }
    install_syntax();
    Ok(())
}

fn installs(
    runner: Arc<dyn StageRunner>,
    front: Hash128,
    stages: &[(Ported, Hash128)],
) -> Installed {
    let mut identity = format!("selfhost front={:032x}", front.0);
    for (stage, key) in stages {
        let _ = write!(identity, " {}={:032x}", stage.name(), key.0);
    }
    let selected = |stage| stages.iter().any(|(s, _)| *s == stage);
    Installed {
        runner,
        check: selected(Ported::Check),
        opt: selected(Ported::Opt),
        emit: selected(Ported::Emit),
        identity,
    }
}

/// The stages this process runs. A test build, whose tests call the driver
/// with nothing selected, takes the embedded front stage on Node
/// processes: `node` on PATH, started by the first file.
fn installed() -> Option<&'static Installed> {
    if let Some(installed) = INSTALLED.get() {
        return Some(installed);
    }
    #[cfg(feature = "testing")]
    FIRST.get_or_init(|| {
        hd_stages::testing::install_parser();
        let (runner, key) = hd_stages::testing::front();
        installs(Arc::clone(runner) as _, *key, &[])
    });
    FIRST.get()
}

/// The ported stages' part of the compiler's identity, when any runs.
pub(crate) fn identity() -> Option<&'static str> {
    installed().map(|i| i.identity.as_str())
}

/// What runs the ported optimizer's stage, when it is selected.
pub(crate) fn opt() -> Option<&'static dyn StageRunner> {
    (installed().filter(|i| i.opt)).map(|i| &*i.runner)
}

/// What the ported stages hold for one run of the driver: the front
/// stage's instance, started by its first job and dropped with the run,
/// and with it every tree and interface it keeps.
///
/// The instance is serial: jobs from the run's threads take turns, so a
/// run on several threads does this work on one. A job's requests are
/// answered from what the run has built already, never by another job;
/// one that asked for one is refused, not left to wait for itself.
#[derive(Default)]
pub(crate) struct Session {
    front: Mutex<Option<Box<dyn Front>>>,
    /// The thread whose job runs.
    serving: Mutex<Option<ThreadId>>,
}

/// `serve`, for the requests of a stage of the driver, which are words. One
/// that is no UTF-8 has no answer, as any other the driver does not know.
pub fn words(serve: &mut dyn FnMut(&str) -> Vec<u8>) -> impl FnMut(&[u8]) -> Vec<u8> {
    move |request| serve(&String::from_utf8_lossy(request))
}

impl Session {
    fn run(
        &self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Given, String> {
        let installed = installed().ok_or("it is not installed")?;
        let here = std::thread::current().id();
        let serving = || self.serving.lock().unwrap_or_else(PoisonError::into_inner);
        if *serving() == Some(here) {
            return Err("an answer to the stage asked it for another job".to_owned());
        }
        let mut front = self.front.lock().unwrap_or_else(PoisonError::into_inner);
        let front = match &mut *front {
            Some(front) => front,
            none => none.insert(installed.runner.front()?),
        };
        *serving() = Some(here);
        let ran = front.run(job, given, &mut words(serve));
        *serving() = None;
        hd_base::work::add(Counter::StageJobs, u64::from(ran.is_ok()));
        ran
    }

    /// The syntax of module text `text`, of file `path`, whose parse the
    /// front stage keeps for the unit's resolution. `HD_WORK`'s
    /// `stage_jobs` counts the stage's jobs, and `stage_parses` the files
    /// parsed.
    ///
    /// # Errors
    /// A stage that is not installed, fails, or gives columns that do not
    /// make a syntax, is a compiler bug: the caller records the stop at
    /// [`Stage::Parse`] (`report_stop`).
    pub(crate) fn syntax(&self, text: &Arc<str>, path: &str) -> Result<Syntax, NotImplemented> {
        let job = format!("syntax {}", file_key(text)).into_bytes();
        let given = Given::Syntax(Box::new(Columns::new(text.as_bytes())));
        self.run(job, given, &mut |_| source(text))
            .and_then(|given| match given {
                Given::Syntax(columns) => columns.finish().map_err(|e| e.0),
                // ruled out: a job's columns stay the kind it was given.
                Given::Unit(_) => Err("a file's job gave a unit".to_owned()),
            })
            .and_then(|syntax| syntax.ok_or_else(|| NOTHING.to_owned()))
            .map_err(|why| {
                NotImplemented::bug(
                    Stage::Parse,
                    format!("the front stage failed on {path}: {why}"),
                )
            })
    }

    /// The front stage's columns for the unit at `path`. `bundle` makes the
    /// unit's job, and `serve` answers its requests. The last column is
    /// std's import index, when a hint made the stage build it.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn resolve(
        &self,
        path: &str,
        bundle: impl FnOnce() -> Vec<u8>,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<UnitColumns, NotImplemented> {
        let ran = self.run(bundle(), Given::Unit(Box::default()), serve);
        ran.and_then(|given| match given {
            Given::Unit(columns) if columns.iter().any(Option::is_some) => Ok(*columns),
            Given::Unit(_) => Err(NOTHING.to_owned()),
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err("a unit's job gave a file".to_owned()),
        })
        .map_err(|why| resolve_bug(path, &why))
    }

    /// The bodies the ported checker gives of the unit at `path`, one
    /// table for each of its `modules` modules, or `None` when it is not
    /// selected. The front stage makes them from the build it holds of the
    /// unit. The Rust checker takes every body a table leaves out;
    /// `HD_WORK`'s `stage_bodies` counts those the stage gave.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn check(
        &self,
        names: &Names<'_>,
        path: &str,
        modules: usize,
        bundle: impl FnOnce() -> Vec<u8>,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Option<Vec<hd_check::ported::Ported>>, NotImplemented> {
        if !installed().is_some_and(|i| i.check) {
            return Ok(None);
        }
        let ran = self.run(bundle(), Given::Unit(Box::default()), serve);
        let given = ran
            .and_then(|given| match given {
                Given::Unit(columns) => {
                    let [bodies, ..] = *columns;
                    bodies.ok_or_else(|| NOTHING.to_owned())
                }
                // ruled out: a job's columns stay the kind it was given.
                Given::Syntax(_) => Err("a unit's job gave a file".to_owned()),
            })
            .and_then(|bytes| {
                crate::unit_stage::bodies(names, &bytes, modules)
                    .ok_or_else(|| "its bodies do not read".into())
            });
        given.map(Some).map_err(|why| {
            NotImplemented::bug(
                Stage::Body,
                format!("the front stage failed on the bodies of unit {path}: {why}"),
            )
        })
    }
}

/// Why a job that gave no column failed.
const NOTHING: &str = "it gave nothing";

/// Gives `hd_syntax` the parser and the lexer its callers use.
fn install_syntax() {
    hd_syntax::install_parser(parse);
    // `hd` installed its own before this one, which the page keeps.
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| {
            let syntax = Session::default().syntax(&Arc::from(text), "a text a tool reads");
            syntax.map(|syntax| syntax.lexed).map_err(|stop| stop.what)
        },
        highlight: |_| Err("this compiler has no highlighter".to_owned()),
    });
}

/// What `hd_syntax::parse` calls: each text in an instance of its own,
/// dropped with its tree.
fn parse(text: &str) -> Result<hd_syntax::Parse, String> {
    let syntax = Session::default().syntax(&Arc::from(text), "a text a tool reads");
    syntax.map(Syntax::into_parse).map_err(|stop| stop.what)
}

/// The answer to the front stage's `source` request: a file it parses
/// now, which it asks for once a run.
pub(crate) fn source(text: &str) -> Vec<u8> {
    hd_base::work::add(Counter::StageParses, 1);
    text.as_bytes().to_vec()
}

/// The stop of a front stage that failed on the unit at `path`.
pub(crate) fn resolve_bug(path: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::UnitIface,
        format!("the front stage failed on unit {path}: {why}"),
    )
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
        installed().is_some_and(|i| i.emit)
    }

    fn emit(
        &self,
        link: &hd_wasm::ported::Link<'_>,
    ) -> hd_base::StageResult<Vec<Option<hd_wasm::ported::Unit>>> {
        // ruled out: a call with no stage; `emits` was asked first.
        let Some(installed) = installed() else {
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

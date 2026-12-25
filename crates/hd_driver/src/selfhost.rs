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
//! be: [`install`] runs before any run of the program at hand, and its
//! stages' keys join the compiler's identity in every toolchain key
//! ([`identity`]), so results a Rust stage produced are never read back as
//! a ported one's, and the other way round. The stages `hd` holds as Wasm
//! are installed first; another that `HD_SELFHOST` names is then built by
//! them and the Rust stages, as a bootstrap's stage 0 builds its stage 1,
//! and a second install adds it.
//!
//! `syntax` alone is a program called once per file. `resolve` is the
//! front stage, one instance that lives for a run of the driver
//! ([`Session`]) and holds the parser and the resolver: a unit is resolved
//! from the trees that instance parsed, and from the interfaces it built,
//! so neither crosses back into hd. With both selected it gives each
//! file's syntax too, so each file is parsed once. What crosses out is
//! what the next Rust stage reads, once: a file's columns, a unit's
//! interface entry and a module's items and scopes.
//!
//! A stage hands back the columns it built and the Rust stages build the
//! rest: when it gives the tree, no Rust parser runs; when it gives tokens
//! only, as a ported lexer does, the Rust parser reads them; when it gives
//! none, the stage declined the file and the Rust lexer and parser take
//! it, so a stage can be ported, and switched on, one part at a time.
//! Tools that lex text outside the pipeline (import hints, docs, the
//! language server) keep the Rust stage until it is deleted.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::ThreadId;

use hd_base::Hash128;
use hd_base::SliceSort as _;
use hd_base::work::Counter;
use hd_resolve::iface::Names;
use hd_syntax::columns::{Columns, Syntax};

use crate::unit_stage::file_key;

pub use crate::unit_stage::UnitEntry;
pub use hd_stages::{Front, Given, StageRunner, UnitColumns};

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
    /// `hd_opt::cleanup`: an instance's body, or an inlined copy, in; the
    /// body its passes make out.
    Opt,
    /// `hd_wasm`'s emission: a link's request in (`hd_wasm::ported`),
    /// stored units out, one per instance it does not refuse.
    Emit,
    /// `hd_wasm`'s link: every unit and what the link knows of the program
    /// in (`hd_wasm::module::request`), the module out.
    Link,
}

impl Ported {
    pub const ALL: [Ported; 6] = [
        Ported::Syntax,
        Ported::Resolve,
        Ported::Check,
        Ported::Opt,
        Ported::Emit,
        Ported::Link,
    ];

    /// Whether this build leaves the stage's Rust implementation out: the
    /// ported one then always runs.
    #[must_use]
    pub fn alone(self) -> bool {
        match self {
            Ported::Syntax => !cfg!(feature = "rust-syntax"),
            Ported::Resolve => !cfg!(feature = "rust-resolve"),
            // The Rust checker takes the bodies the stage leaves out.
            Ported::Check | Ported::Opt => false,
            // The Rust emitter takes the instances the stage refuses.
            Ported::Emit => false,
            // There is no other.
            Ported::Link => true,
        }
    }

    /// The name `HD_SELFHOST` and the `selfhost/` package use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Syntax => "syntax",
            Ported::Resolve => "resolve",
            Ported::Check => "check",
            Ported::Opt => "opt",
            Ported::Emit => "emit",
            Ported::Link => "link",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Ported> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    syntax: bool,
    resolve: bool,
    check: bool,
    opt: bool,
    emit: bool,
    identity: String,
}

/// The selection now. A process installs at most twice (the module's
/// description), so what a selection leaks is bounded.
static INSTALLED: RwLock<Option<&'static Installed>> = RwLock::new(None);

/// Selects `stages` from here on, each with the key of its build (its
/// image's input hash), run by `runner`. No run may be under way.
pub fn install(runner: Arc<dyn StageRunner>, stages: &[(Ported, Hash128)]) {
    let installed = Box::leak(Box::new(installs(runner, stages)));
    *(INSTALLED.write()).unwrap_or_else(PoisonError::into_inner) = Some(installed);
    #[cfg(not(feature = "rust-syntax"))]
    hd_syntax::install_parser(parse);
}

fn installs(runner: Arc<dyn StageRunner>, stages: &[(Ported, Hash128)]) -> Installed {
    let identity = stages
        .iter()
        .fold(String::from("selfhost"), |mut id, (stage, key)| {
            let _ = write!(id, " {}={:032x}", stage.name(), key.0);
            id
        });
    Installed {
        runner,
        syntax: stages.iter().any(|(s, _)| *s == Ported::Syntax),
        resolve: stages.iter().any(|(s, _)| *s == Ported::Resolve),
        check: stages.iter().any(|(s, _)| *s == Ported::Check),
        opt: stages.iter().any(|(s, _)| *s == Ported::Opt),
        emit: stages.iter().any(|(s, _)| *s == Ported::Emit),
        identity,
    }
}

/// The stages this process runs. A test build, whose tests call the driver
/// with nothing selected, takes the embedded stages that have no Rust
/// implementation on one Node process: `node` on PATH, started by the first
/// link or parse.
fn installed() -> Option<&'static Installed> {
    let now = || *INSTALLED.read().unwrap_or_else(PoisonError::into_inner);
    #[cfg(feature = "testing")]
    if now().is_none() {
        install_embedded();
    }
    now()
}

/// Installs the embedded stages, when no other thread has installed any.
#[cfg(feature = "testing")]
fn install_embedded() {
    let mut installed = INSTALLED.write().unwrap_or_else(PoisonError::into_inner);
    if installed.is_some() {
        return;
    }
    hd_stages::testing::install_parser();
    let stages = hd_stages::testing::embedded();
    let keys: Vec<_> = (Ported::ALL.into_iter())
        .filter(|stage| stage.alone())
        .filter_map(|stage| Some((stage, stages.key(stage.name())?)))
        .collect();
    let runner = Arc::clone(&stages.runner) as _;
    *installed = Some(Box::leak(Box::new(installs(runner, &keys))));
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

impl Session {
    fn run(
        &self,
        installed: &Installed,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<Given, String> {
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
        let ran = front.run(job, given, serve);
        *serving() = None;
        hd_base::work::add(Counter::StageCalls, u64::from(ran.is_ok()));
        ran
    }

    /// The syntax of module text `text`, of file `path`: the ported
    /// stage's when one is selected, else the Rust lexer's, which the Rust
    /// parser completes ([`Syntax::into_parse`]). The front stage gives it
    /// when it runs, and keeps the parse for the unit's resolution; else
    /// the syntax stage does. A ported stage that declines the file (it
    /// gives no column) hands it to the Rust stage; `HD_WORK`'s
    /// `stage_calls` and `stage_declined` count both, and `stage_parses`
    /// the files the front stage parsed.
    ///
    /// # Errors
    /// A ported stage that fails, or gives columns that do not make a
    /// syntax, is a compiler bug, as a panic in the Rust stage is: the
    /// caller records the stop at [`Stage::Parse`] (`report_stop`), and no
    /// Rust stage stands in for it, which would hide the bug.
    pub(crate) fn syntax(&self, text: &Arc<str>, path: &str) -> Result<Syntax, NotImplemented> {
        let rust = |why| {
            if Ported::Syntax.alone() {
                return Err(no_result(Ported::Syntax, Stage::Parse, path, why));
            }
            Ok(Syntax::lexed(hd_syntax::lex(text.as_bytes())))
        };
        let Some(installed) = installed().filter(|i| i.syntax) else {
            return rust(NOT_INSTALLED);
        };
        let ported = if installed.resolve {
            let job = format!("syntax {}", file_key(text)).into_bytes();
            let given = Given::Syntax(Box::new(Columns::new(text.as_bytes())));
            self.run(installed, job, given, &mut |_| source(text))
                .and_then(|given| match given {
                    Given::Syntax(columns) => columns.finish().map_err(|e| e.0),
                    // ruled out: a job's columns stay the kind it was given.
                    Given::Unit(_) => Err("a file's job gave a unit".to_owned()),
                })
        } else {
            let ran = installed.runner.syntax(text);
            hd_base::work::add(Counter::StageCalls, u64::from(ran.is_ok()));
            ran
        };
        let ported = ported.map_err(|why| {
            NotImplemented::bug(
                Stage::Parse,
                format!("the ported `syntax` stage failed on {path}: {why}"),
            )
        })?;
        match ported {
            Some(syntax) if syntax.has_tree() || !Ported::Syntax.alone() => Ok(syntax),
            Some(_) => rust("it gave tokens and no tree"),
            None => {
                hd_base::work::add(Counter::StageDeclined, 1);
                rust(DECLINED)
            }
        }
    }

    /// The front stage's columns for the unit at `path`, or `None` when it
    /// is not selected or declines the unit, which the Rust stage then
    /// resolves; `HD_WORK` counts both as for [`Self::syntax`]. `bundle`
    /// makes the unit's job, and `serve` answers its requests. The second
    /// part is std's import index, when a hint made the stage build it.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn resolve(
        &self,
        path: &str,
        bundle: impl FnOnce() -> Vec<u8>,
        serve: &mut dyn FnMut(&str) -> Vec<u8>,
    ) -> Result<(Option<UnitColumns>, Option<Vec<u8>>), NotImplemented> {
        let rust = |why| {
            if Ported::Resolve.alone() {
                return Err(no_result(Ported::Resolve, Stage::UnitIface, path, why));
            }
            Ok(None)
        };
        let Some(installed) = installed().filter(|i| i.resolve) else {
            return rust(NOT_INSTALLED).map(|none| (none, None));
        };
        let mut columns = match self.run(installed, bundle(), Given::Unit(Box::default()), serve) {
            Ok(Given::Unit(columns)) => *columns,
            Ok(Given::Syntax(_)) => return Err(resolve_bug(path, "a unit's job gave a file")),
            Err(why) => return Err(resolve_bug(path, &why)),
        };
        let [.., hints] = &mut columns;
        let hints = hints.take();
        let given = crate::unit_stage::given(columns);
        // A job for the index alone gives no other column.
        if given.is_none() && hints.is_some() {
            return Ok((None, hints));
        }
        hd_base::work::add(Counter::StageDeclined, u64::from(given.is_none()));
        given
            .map_or_else(|| rust(DECLINED), |given| Ok(Some(given)))
            .map(|given| (given, hints))
    }

    /// Whether the front stage runs.
    #[cfg(feature = "rust-resolve")]
    pub(crate) fn resolves() -> bool {
        installed().is_some_and(|i| i.resolve)
    }

    /// The bodies the ported check stage gives of the unit at `path`, one
    /// table for each of its `modules` modules, or `None` when no such stage
    /// is selected. The front stage gives them when it runs, from the build
    /// it holds of the unit; else an instance of the check stage does. The
    /// Rust checker takes every body a table leaves out; `HD_WORK`'s
    /// `stage_bodies` counts those the stage gave.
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
        let Some(installed) = installed().filter(|i| i.check) else {
            return Ok(None);
        };
        let columns = Given::Unit(Box::default());
        let ran = if installed.resolve {
            self.run(installed, bundle(), columns, serve)
        } else {
            let stage = installed.runner.check();
            let ran = stage.and_then(|mut stage| stage.run(bundle(), columns, serve));
            hd_base::work::add(Counter::StageCalls, u64::from(ran.is_ok()));
            ran
        };
        let given = ran
            .and_then(|given| match given {
                Given::Unit(columns) => {
                    let [bodies, ..] = *columns;
                    bodies.ok_or_else(|| "the stage gave no column 1".to_owned())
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
                format!("the ported `check` stage failed on unit {path}: {why}"),
            )
        })
    }
}

const NOT_INSTALLED: &str = "it is not installed";
const DECLINED: &str = "it declined it";

/// The stop of a build that leaves `stage`'s Rust implementation out, when
/// the ported one has no result for `path`: nothing stands in for it.
fn no_result(stage: Ported, at: Stage, path: &str, why: &str) -> NotImplemented {
    let name = stage.name();
    NotImplemented::bug(
        at,
        format!(
            "the ported `{name}` stage has no result for {path}: {why}, and this build has no Rust `{name}` stage"
        ),
    )
}

/// What `hd_syntax::parse` calls in a build without the Rust parser: each
/// text in an instance of its own, dropped with its tree.
#[cfg(not(feature = "rust-syntax"))]
fn parse(text: &str) -> Result<hd_syntax::Parse, String> {
    let syntax = Session::default().syntax(&Arc::from(text), "a text a tool reads");
    syntax
        .map(|syntax| syntax.into_parse(text.as_bytes()))
        .map_err(|stop| stop.what)
}

/// The answer to the front stage's `source` request: a file it parses
/// now, which it asks for once a run.
pub(crate) fn source(text: &str) -> Vec<u8> {
    hd_base::work::add(Counter::StageParses, 1);
    text.as_bytes().to_vec()
}

/// The stop of a resolve stage that failed on the unit at `path`.
pub(crate) fn resolve_bug(path: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::UnitIface,
        format!("the ported `resolve` stage failed on unit {path}: {why}"),
    )
}

/// What a link of this run asks for its units and its module
/// ([`hd_wasm::ported`]): the ported emit stage, where it is selected, the
/// link stage, and the self-host harness's recorder. It holds the run's
/// tables, which write a request and read an answer.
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

/// The units a link takes from the stage; `None` for one the Rust emitter
/// makes. Counts them, and names the most common reasons in the trace.
fn settled(
    units: Vec<Result<hd_wasm::ported::Unit, String>>,
) -> Vec<Option<hd_wasm::ported::Unit>> {
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    let units: Vec<_> = units
        .into_iter()
        .map(|unit| {
            unit.map_err(|why| *refused.entry(why).or_default() += 1)
                .ok()
        })
        .collect();
    let declined: usize = refused.values().sum();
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
    units
}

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
        let mut request = match link.encode(self.pool, self.paths, self.syms) {
            Ok(request) => request,
            // Its tables name a type with no wire form, which every unit
            // reads: the Rust emitter makes this link's units.
            Err(why) => return Ok(settled(vec![Err(why.what); link.len()])),
        };
        let bytes: Arc<[u8]> = std::mem::take(&mut request.bytes).into();
        let answer = installed.runner.emit(&bytes).map_err(|why| {
            NotImplemented::bug(
                Stage::Emit,
                format!("the ported `emit` stage failed: {why}"),
            )
        })?;
        let mut units =
            hd_wasm::ported::read_units(&answer, link, self.pool, self.paths, self.syms)?;
        request.settle(&mut units);
        hd_base::work::add(Counter::StageCalls, 1);
        Ok(settled(units))
    }

    fn link(&self, request: Vec<u8>) -> hd_base::StageResult<Vec<u8>> {
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Link,
                format!("the ported `link` stage failed: {why}"),
            )
        };
        let Some(installed) = installed() else {
            return Err(bug(NOT_INSTALLED));
        };
        let mut answer = installed
            .runner
            .link(&request.into())
            .map_err(|e| bug(&e))?;
        hd_base::work::add(Counter::StageCalls, 1);
        // The answer after a 1, or why there is none after a 0.
        match answer.first() {
            Some(1) => Ok(answer.split_off(1)),
            Some(_) => Err(bug(&String::from_utf8_lossy(&answer[1..]))),
            None => Err(bug("its answer is empty")),
        }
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
                request: request.bytes,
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

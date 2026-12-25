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
//! The front stage always runs, and holds the parser, the resolver and the
//! checker: an instance for each thread of a run of the driver
//! ([`Session`]), which lives as long as the run. A unit is resolved in one
//! of them, from the trees that instance parsed and the interfaces it
//! built; a tree or an interface of another comes in once, in the bytes the
//! driver holds. What crosses out is what the Rust stages after it read,
//! once: a file's columns, a unit's interface entry and a module's items
//! and scopes.
//!
//! A stage of [`Ported`] declines what it has no result for, and its Rust
//! version takes it, so a stage can be ported, and switched on, one part at
//! a time. Tools that parse text outside the pipeline (import hints, docs,
//! the language server) call `hd_syntax::parse`, which runs the front stage
//! too.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use hd_base::{Hash128, HashMap, UnitId};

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
/// stage's instances, each started by a job that finds none idle and
/// dropped with the run, and with it every tree and interface it keeps.
///
/// The run's threads work at once, each in an instance of its own: as many
/// as [`Self::holding`] allows, which is one for a run on one thread. The
/// instances share no memory. A unit belongs to one: the one that takes
/// its first job, which is one that waits for work, the parser of its file
/// where that waits too. The unit's later jobs run there, since that
/// instance holds its build, so they wait for that instance and no other.
/// What an instance needs of another's work it asks the driver for, in
/// bytes: an interface as the store keeps one, a parse as columns, and
/// std's import index as rows.
///
/// A job's requests are answered from what the run has built already. The
/// few that wait ([`crate::skims::FileSkims`], `Run::index_rows`) wait for
/// work under way in an instance that waits for nothing itself. A request
/// that asked for another job is refused, not left to wait for its own.
pub(crate) struct Session {
    instances: Mutex<Instances>,
    /// Told when an instance is free again.
    freed: Condvar,
    /// How many instances the run may hold.
    most: usize,
}

#[derive(Default)]
struct Instances {
    all: Vec<Instance>,
    /// The instance each unit belongs to, once one took a job of it.
    homes: HashMap<UnitId, usize>,
    /// The run's first failure of an instance, which ends the others'
    /// work too: no job starts after it.
    failed: Option<NotImplemented>,
    /// Whether the run reported it.
    told: bool,
}

#[derive(Default)]
struct Instance {
    /// None before its first job, and while a job runs.
    front: Option<Box<dyn Front>>,
    /// The thread whose job runs in it.
    serving: Option<ThreadId>,
}

impl Default for Session {
    /// One instance, for a run on one thread.
    fn default() -> Session {
        Session::holding(1)
    }
}

/// An instance held for one job. Dropping it frees the instance for the
/// next, whatever became of the job.
pub(crate) struct Held<'a> {
    session: &'a Session,
    /// Which of the run's instances it is.
    pub(crate) at: usize,
    front: Option<Box<dyn Front>>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut instances = self.session.lock();
        let instance = &mut instances.all[self.at];
        instance.front = self.front.take();
        instance.serving = None;
        drop(instances);
        // Each waits for its own unit's instance, so all of them look.
        self.session.freed.notify_all();
    }
}

impl Held<'_> {
    /// Runs `job` here, for what `bug` names. `serve` answers its requests.
    ///
    /// # Errors
    /// The stage failed, which `bug` words, and no later job of the run
    /// starts.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        bug: impl FnOnce(&str) -> NotImplemented,
    ) -> Result<Given, NotImplemented> {
        let ran = match &mut self.front {
            Some(front) => front.run(job, given, serve),
            none => installed()
                .ok_or_else(|| "it is not installed".to_owned())
                .and_then(|installed| installed.runner.front())
                .and_then(|front| none.insert(front).run(job, given, serve)),
        };
        hd_base::work::add(Counter::StageJobs, u64::from(ran.is_ok()));
        ran.map_err(|why| {
            let bug = bug(&why);
            self.session.lock().failed.get_or_insert(bug).clone()
        })
    }

    /// The syntax of module text `text`, of file `path`, whose parse this
    /// instance keeps for the unit's resolution. `HD_WORK`'s `stage_jobs`
    /// counts the stage's jobs, and `stage_parses` the files parsed.
    ///
    /// # Errors
    /// A stage that is not installed, fails, or gives columns that do not
    /// make a syntax, is a compiler bug: the caller records the stop at
    /// [`Stage::Parse`] (`report_stop`).
    pub(crate) fn syntax(&mut self, text: &str, path: &str) -> Result<Syntax, NotImplemented> {
        let job = format!("syntax {}", file_key(text)).into_bytes();
        let given = Given::Syntax(Box::new(Columns::new(text.as_bytes())));
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Parse,
                format!("the front stage failed on {path}: {why}"),
            )
        };
        match self.run(job, given, &mut |_| source(text, Wanted::No), bug)? {
            Given::Syntax(columns) => columns
                .finish()
                .map_err(|e| bug(&e.0))?
                .ok_or_else(|| bug(NOTHING)),
            // ruled out: a job's columns stay the kind it was given.
            Given::Unit(_) => Err(bug("a file's job gave a unit")),
        }
    }

    /// The columns the front stage gives for `job`, a job of the unit at
    /// `path`. `serve` answers its requests.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn resolve(
        &mut self,
        path: &str,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, NotImplemented> {
        let bug = |why: &str| resolve_bug(path, why);
        match self.run(job, Given::Unit(Box::default()), serve, bug)? {
            Given::Unit(columns) if columns.iter().any(Option::is_some) => Ok(*columns),
            Given::Unit(_) => Err(bug(NOTHING)),
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err(bug("a unit's job gave a file")),
        }
    }

    /// Runs `job`, which makes std's import index and tells it as an
    /// answer's request does (`index`), so it gives nothing.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn index(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<(), NotImplemented> {
        let bug = |why: &str| resolve_bug("std", why);
        self.run(job, Given::Unit(Box::default()), serve, bug)
            .map(drop)
    }

    /// The bodies the ported checker gives for `job`, of the unit at
    /// `path`: one table for each of its `modules` modules. The front stage
    /// makes them from the build it holds of the unit. The Rust checker
    /// takes every body a table leaves out; `HD_WORK`'s `stage_bodies`
    /// counts those the stage gave.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn check(
        &mut self,
        names: &Names<'_>,
        (path, modules): (&str, usize),
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<hd_check::ported::Ported>, NotImplemented> {
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Body,
                format!("the front stage failed on the bodies of unit {path}: {why}"),
            )
        };
        match self.run(job, Given::Unit(Box::default()), serve, bug)? {
            Given::Unit(columns) => {
                let [bodies, ..] = *columns;
                let bytes = bodies.ok_or_else(|| bug(NOTHING))?;
                crate::unit_stage::bodies(names, &bytes, modules)
                    .ok_or_else(|| bug("its bodies do not read"))
            }
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err(bug("a unit's job gave a file")),
        }
    }
}

impl Session {
    /// At most `most` instances, for a run on that many threads.
    pub(crate) fn holding(most: usize) -> Session {
        Session {
            instances: Mutex::default(),
            freed: Condvar::new(),
            most: most.max(1),
        }
    }

    /// Whether the run may hold several instances, so that one's work is
    /// another's to ask for.
    pub(crate) fn shares(&self) -> bool {
        self.most > 1
    }

    /// When `e` is the failure that ended the run's work, which every later
    /// job gives its caller too: whether this is the first call about it,
    /// to report it once.
    pub(crate) fn ended_by(&self, e: &NotImplemented) -> Option<bool> {
        let mut instances = self.lock();
        let failed = instances.failed.as_ref()?;
        (failed.what == e.what).then(|| !std::mem::replace(&mut instances.told, true))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Instances> {
        self.instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// An instance for a job of `unit`, which belongs to it from now on, or
    /// for a job of no unit. A unit's first job takes the instance `near`
    /// where that waits for work, else another that does, else a new one,
    /// and waits only when the run holds as many as it may. cost: a look at
    /// each instance per job.
    ///
    /// # Errors
    /// An instance failed, or this thread answers a job's request now.
    pub(crate) fn hold(
        &self,
        unit: Option<UnitId>,
        near: Option<usize>,
    ) -> Result<Held<'_>, NotImplemented> {
        let here = std::thread::current().id();
        let mut instances = self.lock();
        loop {
            if let Some(failed) = &instances.failed {
                return Err(failed.clone());
            }
            if instances.all.iter().any(|i| i.serving == Some(here)) {
                let what = "an answer to the front stage asked it for another job";
                return Err(NotImplemented::bug(Stage::UnitIface, what.to_owned()));
            }
            let free = |at: &usize| instances.all[*at].serving.is_none();
            let at = match unit.and_then(|unit| instances.homes.get(&unit)) {
                Some(home) => Some(*home).filter(free),
                None => near
                    .filter(free)
                    .or_else(|| (0..instances.all.len()).find(free))
                    .or_else(|| {
                        (instances.all.len() < self.most).then(|| {
                            instances.all.push(Instance::default());
                            instances.all.len() - 1
                        })
                    }),
            };
            if let Some(at) = at {
                if let Some(unit) = unit {
                    instances.homes.insert(unit, at);
                }
                let instance = &mut instances.all[at];
                instance.serving = Some(here);
                return Ok(Held {
                    session: self,
                    at,
                    front: instance.front.take(),
                });
            }
            instances = self
                .freed
                .wait(instances)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Whether `HD_SELFHOST` names the checker, whose job
/// [`Held::check`] is.
pub(crate) fn checks() -> bool {
    installed().is_some_and(|i| i.check)
}

/// Why a job that gave no column failed.
const NOTHING: &str = "it gave nothing";

/// Gives `hd_syntax` the parser and the lexer its callers use.
fn install_syntax() {
    hd_syntax::install_parser(parse);
    // `hd` installed its own before this one, which the page keeps.
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| {
            let syntax = alone(text);
            syntax.map(|syntax| syntax.lexed).map_err(|stop| stop.what)
        },
        highlight: |_| Err("this compiler has no highlighter".to_owned()),
    });
}

/// What `hd_syntax::parse` calls: each text in an instance of its own,
/// dropped with its tree.
fn parse(text: &str) -> Result<hd_syntax::Parse, String> {
    alone(text)
        .map(Syntax::into_parse)
        .map_err(|stop| stop.what)
}

fn alone(text: &str) -> Result<Syntax, NotImplemented> {
    Session::default()
        .hold(None, None)?
        .syntax(text, "a text a tool reads")
}

/// Whether other instances want the parse an instance makes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    No,
    Yes,
}

/// The answer to the front stage's `source` request when it is to parse
/// `text`, which happens once a run. Where the parse is `wanted`, the stage
/// tells it back (`parsed`).
pub(crate) fn source(text: &str, wanted: Wanted) -> Vec<u8> {
    hd_base::work::add(Counter::StageParses, 1);
    let mut answer = Vec::with_capacity(text.len() + 1);
    answer.push(u8::from(wanted == Wanted::Yes));
    answer.extend_from_slice(text.as_bytes());
    answer
}

/// The answer to `source` that holds a parse another instance made, which
/// `write` adds (`hd_syntax::columns::write_file`).
pub(crate) fn parsed(write: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut answer = vec![2];
    write(&mut answer);
    answer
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

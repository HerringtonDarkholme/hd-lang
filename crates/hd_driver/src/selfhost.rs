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

use hd_base::work::Counter;
use hd_base::{Hash128, HashMap, UnitId};
use hd_iface::iface::Names;
use hd_syntax::columns::{Columns, Syntax};

use crate::host_declarations;
use crate::unit_stage::file_key;

pub use crate::unit_stage::UnitEntry;
pub use hd_stages::{Front, Given, StageRunner, UnitColumns};

/// A stage that is written in hd and that `HD_SELFHOST` can name. The
/// optimizer still has a Rust version, which takes what the hd one declines.
/// The parser, the resolver and the checker have none: the front stage always
/// runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// The optimizer and the ownership passes, which have no Rust
    /// implementation: an instance's body in; the body its passes make out.
    Opt,
    /// `hd_wasm`'s emission and link, which have no Rust implementation:
    /// a link's instances in (`hd_wasm::ported`), their stored units out;
    /// then every unit and what the link knows of the program in
    /// (`hd_wasm::module::request`), the module out.
    Code,
}

impl Ported {
    pub const ALL: [Ported; 2] = [Ported::Opt, Ported::Code];

    /// The name `HD_SELFHOST` and the `selfhost/` package use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Ported::Opt => "opt",
            Ported::Code => "code",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Ported> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    opt: bool,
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

/// Runs the front stage of key `front` and the embedded `stages` until
/// [`install`] selects others, whose programs they build: each one's key
/// holds theirs ([`identity`]).
///
/// # Errors
/// Stages are already selected.
pub fn install_first(
    runner: Arc<dyn StageRunner>,
    front: Hash128,
    stages: &[(Ported, Hash128)],
) -> Result<(), String> {
    let first = installs(runner, front, stages);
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
        opt: selected(Ported::Opt),
        identity,
    }
}

/// The stages this process runs. A test build, whose tests call the driver
/// with nothing selected, takes the embedded stages, which the first job of
/// each starts ([`embedded`]).
fn installed() -> Option<&'static Installed> {
    if let Some(installed) = INSTALLED.get() {
        return Some(installed);
    }
    #[cfg(feature = "testing")]
    FIRST.get_or_init(|| {
        hd_stages::testing::install_parser();
        let embedded = embedded();
        let runner = Arc::clone(&embedded.runner);
        let stages = [(Ported::Opt, embedded.opt), (Ported::Code, embedded.code)];
        installs(runner, embedded.front, &stages)
    });
    FIRST.get()
}

/// The stages of a process of tests: on Node, or, as in `hd`, on Wasmtime
/// when this crate has the `wasmtime` feature. Their images are then in
/// `target/stages/native`, which every test process of the checkout shares
/// (`hd_run_wasmtime::kept_stage`).
///
/// # Panics
/// A stage's file cannot be written.
#[cfg(feature = "testing")]
#[must_use]
pub fn embedded() -> &'static hd_stages::testing::Embedded {
    #[cfg(feature = "wasmtime")]
    {
        use hd_stages::testing::Embedded;
        static STAGES: OnceLock<Embedded> = OnceLock::new();
        STAGES.get_or_init(|| {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
            let stages = hd_stages_wasmtime::Stages::kept_in(dir.as_ref());
            Embedded::on(Arc::new(stages))
        })
    }
    #[cfg(not(feature = "wasmtime"))]
    hd_stages::testing::embedded()
}

/// The ported stages' part of the compiler's identity, when any runs.
#[must_use]
pub fn identity() -> Option<&'static str> {
    installed().map(|i| i.identity.as_str())
}

/// What runs the optimizer's stage.
///
/// # Errors
/// A client installed no stage, or none that optimizes.
pub(crate) fn opt() -> Result<&'static dyn StageRunner, String> {
    let installed = installed().filter(|i| i.opt);
    Ok(&*installed.ok_or(NOT_INSTALLED)?.runner)
}

/// What the ported stages hold for one run of the driver: the front
/// stage's instances, each started by a job that finds none idle and
/// dropped with the run, and with it every tree and interface it keeps.
///
/// The run's threads work at once, each in an instance of its own: as many
/// as [`Self::holding`] allows, which is one for a run on one thread. A
/// thread takes the instance it had last, whose units and modules its next
/// job is most likely about ([`hd_sched::Spawn::near`]). The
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
    /// The instances that took a job of each unit, in order: the first has
    /// its build, and a later one what it built for its own jobs.
    homes: HashMap<UnitId, Vec<usize>>,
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
    /// The thread whose job ran in it last, or runs in it.
    served: Option<ThreadId>,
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
                .ok_or_else(|| NOT_INSTALLED.to_owned())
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

    /// What the checker gives for `job`, of the unit at `path`: each of its
    /// `modules`, made from the build this instance holds of the unit.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn check(
        &mut self,
        (path, modules): (&str, &[crate::unit_stage::Checking]),
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<crate::unit_stage::CheckedModule>, NotImplemented> {
        self.checked(path, job, serve, |bytes| {
            crate::unit_stage::bodies(bytes, modules)
        })
    }

    /// What the templates of a module ask of the members of a tuple or a
    /// union ([`crate::unit_stage::plans`]), for `job`, of the module at
    /// `path`.
    ///
    /// # Errors
    /// As [`Self::syntax`]'s.
    pub(crate) fn plans(
        &mut self,
        names: &Names<'_>,
        path: &str,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<crate::unit_stage::TemplatePlan>, NotImplemented> {
        self.checked(path, job, serve, |bytes| {
            crate::unit_stage::plans(names, bytes)
        })
    }

    /// The first column that `job`, a check of what is at `path`, gives, which
    /// `read` reads.
    fn checked<T>(
        &mut self,
        path: &str,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        read: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<T, NotImplemented> {
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Body,
                format!("the front stage failed on the bodies of {path}: {why}"),
            )
        };
        match self.run(job, Given::Unit(Box::default()), serve, bug)? {
            Given::Unit(columns) => {
                let [answer, ..] = *columns;
                read(&answer.ok_or_else(|| bug(NOTHING))?)
                    .ok_or_else(|| bug("its answer does not read"))
            }
            // ruled out: a job's columns stay the kind it was given.
            Given::Syntax(_) => Err(bug("a unit's job gave a file")),
        }
    }
}

/// An error of several modules (`selfhost/src/check/joined.hd`, `Told`): the
/// module's index among the job's parts, that of the place there, and what is
/// wrong.
pub(crate) struct Told {
    pub part: usize,
    pub place: usize,
    pub code: hd_diag::Code,
    pub message: String,
}

/// A run of the statements of one module of a cycle: the module's index among
/// the job's parts, its statements, and their instructions.
pub(crate) struct OrderRun {
    pub part: usize,
    pub stmts: std::ops::Range<u32>,
    pub insts: std::ops::Range<u32>,
}

/// Two implementations that overlap, each its unit's path and its own: the one
/// at fault, and an earlier one.
pub(crate) struct Overlap {
    pub item: (String, String),
    pub beside: (String, String),
    pub message: String,
}

/// Reads what `write_told` of `selfhost/src/check/joint.hd` wrote.
fn read_told(r: &mut hd_base::wire::Reader<'_>) -> Option<Vec<Told>> {
    (0..r.count())
        .map(|_| {
            Some(Told {
                part: r.u32() as usize,
                place: r.u32() as usize,
                code: hd_diag::Code::from_name(r.str())?,
                message: r.str().to_owned(),
            })
        })
        .collect()
}

impl Held<'_> {
    /// The errors of several modules, where `parts` holds what the check stage
    /// gave of each: for `unit`, [`crate::joint::Joint::part`] of the
    /// modules of a unit; for `reach`, [`crate::joint::Flow::part`] of
    /// those of a package.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn judge(
        &mut self,
        ask: &str,
        parts: &[&[u8]],
    ) -> Result<Vec<Told>, NotImplemented> {
        self.ask(ask, parts, read_told)
    }

    /// How the statements of the modules of a cycle run, whose
    /// [`crate::joint::Flow::part`]s are `parts`, or why none can run next.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn order(
        &mut self,
        parts: &[&[u8]],
    ) -> Result<Result<Vec<OrderRun>, Vec<Told>>, NotImplemented> {
        self.ask("order", parts, |r| {
            if r.u8() != 0 {
                return read_told(r).map(Err);
            }
            let run = |r: &mut hd_base::wire::Reader<'_>| OrderRun {
                part: r.u32() as usize,
                stmts: r.u32()..r.u32(),
                insts: r.u32()..r.u32(),
            };
            Some(Ok((0..r.count()).map(|_| run(r)).collect()))
        })
    }

    /// Where the packages' `[host]` tables and their traits marked `@host`
    /// disagree: `answer` of `selfhost/src/check/hosts.hd`, which says what
    /// `asked` holds.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn hosts(
        &mut self,
        asked: &[u8],
    ) -> Result<Vec<host_declarations::Told>, NotImplemented> {
        self.ask("hosts", &[asked], |r| Some(host_declarations::read_told(r)))
    }

    /// The implementations that overlap in `units`, each a path and whether
    /// the check stage judges its modules, and that no unit's check finds:
    /// `apart` of `selfhost/src/check/coherence.hd`.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn apart<'u>(
        &mut self,
        units: impl Iterator<Item = (&'u str, bool)>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<Overlap>, NotImplemented> {
        let mut job = String::from("apart\n");
        for (path, judged) in units {
            job.push(if judged { '+' } else { '-' });
            job.push_str(path);
            job.push('\n');
        }
        self.answer("apart", Stage::Coherence, job.into_bytes(), serve, |r| {
            let at = |r: &mut hd_base::wire::Reader<'_>| (r.str().to_owned(), r.str().to_owned());
            let count = r.count();
            let one = |_| Overlap {
                item: at(r),
                beside: at(r),
                message: r.str().to_owned(),
            };
            Some((0..count).map(one).collect())
        })
    }

    /// The finding that a `dbg` of the fetched package `package` makes.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn fetched(
        &mut self,
        package: &str,
    ) -> Result<(hd_diag::Code, String), NotImplemented> {
        let job = format!("fetched {package}").into_bytes();
        let none = &mut |_: &[u8]| Vec::new();
        self.answer(
            "fetched",
            Stage::Body,
            job,
            none,
            crate::lints::read_fetched,
        )
    }

    /// What the loop of a run does next (`selfhost/src/graph/job.hd`), whose
    /// job is `job`.
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn graph(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, NotImplemented> {
        self.answer("graph", Stage::UnitGraph, job, serve, |r| {
            Some(r.rest().to_vec())
        })
    }

    /// The answer to an editor's question `job` (`selfhost/src/ide/answer.hd`).
    ///
    /// # Errors
    /// As [`Self::check`]'s.
    pub(crate) fn editor(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, NotImplemented> {
        self.answer("editor", Stage::Body, job, serve, |r| {
            Some(r.rest().to_vec())
        })
    }

    /// The answer to the job `ask` about `parts`, which `read` reads.
    fn ask<T>(
        &mut self,
        ask: &str,
        parts: &[&[u8]],
        read: impl FnOnce(&mut hd_base::wire::Reader<'_>) -> Option<T>,
    ) -> Result<T, NotImplemented> {
        let mut job = hd_base::wire::Writer::default();
        job.bytes.extend_from_slice(ask.as_bytes());
        job.bytes.push(b'\n');
        job.len_of(parts);
        for part in parts {
            job.blob(part);
        }
        self.answer(
            ask,
            Stage::PackageResult,
            job.bytes,
            &mut |_| Vec::new(),
            read,
        )
    }

    /// The answer to `job`, which `read` reads: the job `ask`, of the stage
    /// `stage`.
    fn answer<T>(
        &mut self,
        ask: &str,
        stage: Stage,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        read: impl FnOnce(&mut hd_base::wire::Reader<'_>) -> Option<T>,
    ) -> Result<T, NotImplemented> {
        let bug = |why: &str| {
            let what = format!("the front stage failed on the job `{ask}`: {why}");
            NotImplemented::bug(stage, what)
        };
        let given = Given::Unit(Box::default());
        let Given::Unit(columns) = self.run(job, given, serve, bug)? else {
            // ruled out: a job's columns stay the kind it was given.
            return Err(bug("a job of modules gave a file"));
        };
        let [answer, ..] = *columns;
        let bytes = answer.ok_or_else(|| bug(NOTHING))?;
        let mut r = hd_base::wire::Reader::new(&bytes);
        read(&mut r)
            .filter(|_| r.ok() && r.at_end())
            .ok_or_else(|| bug("its answer does not read"))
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

    /// An instance for a job of `unit`, or for a job of no unit: the one this
    /// thread had last, so that the scheduler, which gives a thread the
    /// tasks near what it ran (`hd_sched::Spawn::near`), gives them to the
    /// instance that has what they read; else the first free one of those
    /// that worked on the unit before, the instance `near`, any other, else
    /// a new one. It waits only when the run holds
    /// as many as it may and all of them work, so a unit's large job never
    /// holds up its small ones. cost: a look at each instance per job.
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
            let homes = unit.and_then(|unit| instances.homes.get(&unit));
            let own = instances.all.iter().position(|i| i.served == Some(here));
            let at = (own.into_iter())
                .chain(homes.into_iter().flatten().copied())
                .chain(near)
                .chain(0..instances.all.len())
                .find(free)
                .or_else(|| {
                    (instances.all.len() < self.most).then(|| {
                        instances.all.push(Instance::default());
                        instances.all.len() - 1
                    })
                });
            if let Some(at) = at {
                if let Some(unit) = unit {
                    let homes = instances.homes.entry(unit).or_default();
                    if !homes.contains(&at) {
                        homes.push(at);
                    }
                }
                let instance = &mut instances.all[at];
                instance.serving = Some(here);
                instance.served = Some(here);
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

/// Why a job that gave no column failed.
const NOT_INSTALLED: &str = "it is not installed";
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
        modules: |job, ask| {
            static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| {
                let installed = installed().ok_or(NOT_INSTALLED)?;
                installed.runner.tool(hd_stages::Program::Lex)
            });
            TEXTS.modules(job, ask)
        },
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
    answer.extend_from_slice(text.as_bytes());
    answer.push(u8::from(wanted == Wanted::Yes));
    answer
}

/// The answer to `source` that holds a parse another instance made, which
/// `write` adds (`hd_syntax::columns::write_file`).
pub(crate) fn parsed(write: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut answer = Vec::new();
    write(&mut answer);
    answer.push(2);
    answer
}

/// The stop of a front stage that failed on the unit at `path`.
pub(crate) fn resolve_bug(path: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::UnitIface,
        format!("the front stage failed on unit {path}: {why}"),
    )
}

/// What a job asks of the code stage, its last byte
/// (`selfhost/src/bin/code_stage.hd`).
#[derive(Clone, Copy)]
enum Asked {
    Units = 1,
    /// The byte before it is how many instances may take part.
    Module = 2,
    Part = 3,
}

/// The answer of `stage`, an instance of the code stage, to `job`; `serve`
/// answers what it asks meanwhile.
fn answer(
    stage: &mut dyn Front,
    asked: Asked,
    mut job: Vec<u8>,
    serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    // A request of 80 MB would grow to 160.
    job.reserve_exact(1);
    job.push(asked as u8);
    let Given::Unit(columns) = stage.run(job, Given::Unit(Box::default()), serve)? else {
        return Err("a unit's job gave a file".to_owned());
    };
    let [answer, rest @ ..] = *columns;
    if rest.iter().any(Option::is_some) {
        return Err("it gave a column that is not its answer".to_owned());
    }
    answer.ok_or_else(|| "it gave no answer".to_owned())
}

/// The units that `request` asks for, from an instance of the code stage,
/// whose questions `serve` answers.
///
/// cost: one copy of the request and one of the answer.
fn units(request: Vec<u8>, serve: &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Result<Vec<u8>, String> {
    let installed = installed().ok_or(NOT_INSTALLED)?;
    let mut stage = installed.runner.code()?;
    let units = answer(&mut *stage, Asked::Units, request, serve)?;
    hd_base::work::add(Counter::StageCalls, 1);
    Ok(units)
}

/// The module that `request` asks for. The instance that links gives parts of
/// its functions to a [`Crew`] of others.
///
/// cost: two copies of the request, one for its instance and one that the
/// crew's jobs are cut from, and one of the answer, besides the crew's.
fn module(mut request: Vec<u8>) -> Result<Vec<u8>, String> {
    let installed = installed().ok_or(NOT_INSTALLED)?;
    let mut stage = installed.runner.code()?;
    let threads = hd_sched::map_width();
    // Two members a thread, so that a slow core leaves no thread idle for
    // long. Alone, the instance that links does the work itself.
    let members = if threads == 1 { 1 } else { 2 * threads };
    let kept = if members == 1 {
        Vec::new()
    } else {
        request.clone()
    };
    let mut crew = Crew::new(&*installed.runner, members, kept);
    request.push(u8::try_from(crew.members.len()).unwrap_or(u8::MAX));
    let module = answer(&mut *stage, Asked::Module, request, &mut |jobs| {
        crew.run(jobs).unwrap_or_else(|why| {
            crew.failed.get_or_insert(why);
            Vec::new()
        })
    });
    hd_base::work::add(Counter::StageCalls, 1);
    // A member's failure is why the instance that links has none.
    crew.failed.map_or(module, Err)
}

/// The instances of the code stage that take parts of one link's work, each on
/// a thread of the task's (`selfhost/src/wasm_opt/parts.hd`): rustc's
/// `CodegenContext` hands modules to its threads the same way, but an
/// instance's heap is its own, so what crosses is written out.
struct Crew<'a> {
    runner: &'a dyn StageRunner,
    /// The link's request, whose stored code its jobs leave out.
    request: Vec<u8>,
    /// Each starts at its first job.
    members: Vec<Mutex<Option<Box<dyn Front>>>>,
    failed: Option<String>,
}

impl<'a> Crew<'a> {
    fn new(runner: &'a dyn StageRunner, members: usize, request: Vec<u8>) -> Self {
        Crew {
            runner,
            request,
            members: (0..members).map(|_| Mutex::default()).collect(),
            failed: None,
        }
    }

    /// The members' answers, one after another, to `jobs`, a list of one job
    /// for each of the first ones: its bytes, and its holes.
    ///
    /// cost: two copies of each job and each answer. The request's part of a
    /// job is copied on its member's thread, as the jobs hold most of it.
    fn run(&self, jobs: &[u8]) -> Result<Vec<u8>, String> {
        let mut r = hd_base::wire::Reader::new(jobs);
        let n = r.count();
        let jobs: Vec<_> = (self.members.iter().take(n))
            .map(|member| {
                let job = r.blob();
                let holes: Vec<[u32; 3]> = (0..r.count())
                    .map(|_| [r.u32(), r.u32(), r.u32()])
                    .collect();
                (member, job, holes)
            })
            .collect();
        let form = || "it asks for a crew in another form".to_owned();
        if !r.ok() || jobs.len() != n {
            return Err(form());
        }
        let answers = hd_sched::par_map(&jobs, |(member, job, holes)| {
            let job = filled(job, holes, &self.request).ok_or_else(form)?;
            let _span =
                hd_base::trace::span("phase", || format!("link: a part, {} bytes", job.len()));
            let mut member = member.lock().unwrap_or_else(PoisonError::into_inner);
            let stage = match &mut *member {
                Some(stage) => stage,
                none => none.insert(self.runner.code()?),
            };
            answer(&mut **stage, Asked::Part, job, &mut |_| Vec::new())
        });
        Ok(answers.into_iter().collect::<Result<Vec<_>, _>>()?.concat())
    }
}

/// `job` with its holes filled: at each place, so many bytes from so far on in
/// `request` (`Hole` of `selfhost/src/wasm_opt/stored.hd`).
fn filled(job: &[u8], holes: &[[u32; 3]], request: &[u8]) -> Option<Vec<u8>> {
    let whole = holes.iter().map(|&[_, _, len]| len as usize).sum::<usize>();
    let mut out = Vec::with_capacity(job.len() + whole + 1);
    let mut done = 0;
    for &[at, from, len] in holes {
        let (at, from) = (at as usize, from as usize);
        out.extend_from_slice(job.get(done..at)?);
        out.extend_from_slice(request.get(from..from.checked_add(len as usize)?)?);
        done = at;
    }
    out.extend_from_slice(job.get(done..)?);
    Some(out)
}

/// The answers of one crew of `members` instances of `runner`'s code stage to
/// each of `lists`, one list of jobs after another, whose holes `request`
/// fills.
#[cfg(feature = "testing")]
#[must_use]
pub fn crew_answers(
    runner: &dyn StageRunner,
    members: usize,
    request: &[u8],
    lists: &[Vec<u8>],
) -> Vec<Result<Vec<u8>, String>> {
    let crew = Crew::new(runner, members, request.to_vec());
    lists.iter().map(|jobs| crew.run(jobs)).collect()
}

/// What the emitter was asked and what the compiler answered it, for the
/// runner of the Wasm optimizer's passes (`selfhost/tests/wasm_opt/run.ts`):
/// the request, then each answer, a blob apiece.
#[cfg(feature = "testing")]
pub mod recording {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, PoisonError};

    use hd_base::wire::Writer;

    static ON: AtomicBool = AtomicBool::new(false);
    static TAKEN: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

    /// Whether requests are recorded from now on.
    pub fn record(on: bool) {
        ON.store(on, Ordering::Relaxed);
    }

    /// The recordings of the requests that ended since the last call.
    #[must_use]
    pub fn take() -> Vec<Vec<u8>> {
        std::mem::take(&mut *TAKEN.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(super) struct Recording(Option<Writer>);

    pub(super) fn start(request: &[u8]) -> Recording {
        Recording(ON.load(Ordering::Relaxed).then(|| {
            let mut w = Writer::default();
            w.blob(request);
            w
        }))
    }

    impl Recording {
        pub(super) fn answered(&mut self, answer: &[u8]) {
            if let Some(w) = &mut self.0 {
                w.blob(answer);
            }
        }

        pub(super) fn done(self) {
            let mut taken = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
            taken.extend(self.0.map(|w| w.bytes));
        }
    }
}

/// What a link of this run asks the code stage for its units and its module
/// ([`hd_wasm::ported`]). It holds the
/// run's tables, which write a request and read an answer.
pub(crate) struct Emit<'a> {
    pub(super) env: &'a super::Env<'a>,
    /// The table of each host trait whose provider is a C library's.
    pub(crate) c_tables: &'a hd_base::HashMap<hd_base::DefId, hd_host_abi::c::Table>,
    pub(crate) pool: &'a hd_types::InternPool,
    pub(crate) paths: &'a hd_intern::PathTable,
    pub(crate) syms: &'a hd_intern::ShardedInterner,
}

impl hd_wasm::ported::Emitter for Emit<'_> {
    /// cost: one encoding of the request and one read of the answer;
    /// `HD_WORK`'s `stage_units` counts the units.
    fn emit(
        &self,
        link: &hd_wasm::ported::Link<'_, '_>,
    ) -> hd_base::StageResult<Vec<hd_wasm::ported::Answer>> {
        let bug = |why: String| {
            NotImplemented::bug(
                Stage::Emit,
                format!("the ported `code` stage failed: {why}"),
            )
        };
        let (settings, mut told) = (self.env.opt_settings())
            .ok_or_else(|| bug("its settings have no wire form".to_owned()))?;
        let bytes = link.encode(&settings, self.pool, self.paths, self.syms)?;
        #[cfg(feature = "testing")]
        let mut recording = recording::start(&bytes);
        let of_link = super::table_stage::OfLink {
            callee: Some(&|row| link.callee_body(row)),
            c: self.c_tables,
            given: std::cell::RefCell::default(),
        };
        let answer = self::units(bytes, &mut |request| {
            let request = String::from_utf8_lossy(request);
            let given = (self.env).link_answer(&request, &mut told, &of_link);
            #[cfg(feature = "testing")]
            recording.answered(&given);
            given
        })
        .map_err(bug)?;
        #[cfg(feature = "testing")]
        recording.done();
        let units = hd_wasm::ported::read_units(&answer, link, self.pool, self.paths, self.syms)?;
        hd_base::work::add(Counter::StageUnits, units.len() as u64);
        Ok(units)
    }

    fn tables(
        &self,
        asks: &hd_wasm::ported::TableAsks<'_>,
    ) -> hd_base::StageResult<hd_wasm::ported::Program> {
        self.env.program_tables(asks, self.c_tables)
    }

    fn link(&self, request: Vec<u8>) -> hd_base::StageResult<Vec<u8>> {
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Link,
                format!("the ported `code` stage failed: {why}"),
            )
        };
        let mut answer = module(request).map_err(|e| bug(&e))?;
        // The answer after a 1, or why there is none after a 0.
        match answer.first() {
            Some(1) => Ok(answer.split_off(1)),
            Some(_) => Err(bug(&String::from_utf8_lossy(&answer[1..]))),
            None => Err(bug("its answer is empty")),
        }
    }
}

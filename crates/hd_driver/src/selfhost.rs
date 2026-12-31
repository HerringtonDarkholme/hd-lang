//! Ported stages (#3389, the stage-by-stage port of #3384): a compiler
//! stage written in hd, run in place of the Rust stage it replaces. The
//! parser and the resolver are the only ones there are.
//!
//! The driver calls a stage through a [`StageRunner`], which the client
//! supplies (`hd_command`'s runs a release image on `hd_engine` or a module
//! on Node; the page runs a module beside the compiler's). The stage reads its input and gives its
//! output through its package host trait, which the runner provides: the
//! source in, and the answer out, lent for one call, with one copy.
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
//! ([`Session`]), which lives until the run has checked all and starts to
//! build its program ([`Session::end`]). A unit is resolved in one of them,
//! from the trees that instance parsed and the interfaces it built; a tree or
//! an interface of another comes in once, in the bytes the driver holds. What
//! crosses out is what the Rust stages after it read, once: a file's columns,
//! a unit's interface entry and a module's items and scopes.
//!
//! A stage of [`Ported`] declines what it has no result for, and its Rust
//! version takes it, so a stage can be ported, and switched on, one part at
//! a time.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use hd_base::syntax::columns::File;
use hd_base::work::Counter;
use hd_base::{Hash128, hash128};

use crate::unit_bytes::UnitBytes;

pub use hd_stages::{Front, StageRunner, UnitColumns};

/// A stage beside the front one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// The optimizer and the ownership passes, which have no Rust
    /// implementation: an instance's body in; the body its passes make out.
    Opt,
    /// The emission and the link, which have no Rust implementation: a
    /// collected program in (`crate::link`), its module out.
    Code,
}

impl Ported {
    /// The name that the `selfhost/` package uses.
    fn name(self) -> &'static str {
        match self {
            Ported::Opt => "opt",
            Ported::Code => "code",
        }
    }
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    opt: bool,
    identity: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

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
    install_lexer();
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
    #[cfg(feature = "testing")]
    INSTALLED.get_or_init(|| {
        hd_stages::testing::install_lexer();
        let embedded = embedded();
        let runner = Arc::clone(&embedded.runner);
        let stages = [(Ported::Opt, embedded.opt), (Ported::Code, embedded.code)];
        installs(runner, embedded.front, &stages)
    });
    INSTALLED.get()
}

/// The stages of a process of tests: on Node, or, as in `hd`, in process
/// when this crate has the feature `native`. Their images are then in
/// `target/stages/native`, which every test process of the checkout shares
/// (`hd_host::kept_stage`).
///
/// # Panics
/// A stage's file cannot be written.
#[cfg(feature = "testing")]
#[must_use]
pub fn embedded() -> &'static hd_stages::testing::Embedded {
    #[cfg(feature = "native")]
    {
        use hd_stages::testing::Embedded;
        static STAGES: OnceLock<Embedded> = OnceLock::new();
        STAGES.get_or_init(|| {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/stages/native");
            let stages = hd_stages_native::Stages::kept_in(dir.as_ref());
            Embedded::on(Arc::new(stages))
        })
    }
    #[cfg(not(feature = "native"))]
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
/// thread takes the instance it had last, and a worker of the front half keeps
/// its own until that is done ([`Run::front_half`]). The instances share no
/// memory. What an instance needs of another's work it asks the driver for, in
/// bytes: an interface as the store keeps one, a parse as columns, and std's
/// import index as rows.
///
/// A job's requests are answered from what the run has built already. The
/// few that wait (a file's skim, the import index) wait for
/// work under way in an instance that waits for nothing itself. A request
/// that asked for another job is refused, not left to wait for its own.
///
/// [`Run::front_half`]: crate::Run::front_half
#[derive(Clone)]
enum StageKind {
    Front,
    Opt(Arc<[u8]>),
}

pub(crate) struct Session {
    kind: StageKind,
    instances: Mutex<Instances>,
    /// Told when an instance is free again.
    freed: Condvar,
    /// How many instances the run may hold.
    most: usize,
}

#[derive(Default)]
struct Instances {
    all: Vec<Instance>,
    /// The run's first failure of an instance, which ends the others'
    /// work too: no job starts after it.
    failed: Option<NotImplemented>,
    /// Whether that failure has already been reported to the run's diagnostics.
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
    at: usize,
    front: Option<Box<dyn Front>>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut instances = self.session.lock();
        let instance = &mut instances.all[self.at];
        instance.front = self.front.take();
        instance.serving = None;
        drop(instances);
        self.session.freed.notify_one();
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
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        bug: impl FnOnce(&str) -> NotImplemented,
    ) -> Result<UnitColumns, NotImplemented> {
        let ran = match &mut self.front {
            Some(front) => front.run(job, serve),
            none => {
                let fresh = match &self.session.kind {
                    StageKind::Front => installed()
                        .ok_or_else(|| NOT_INSTALLED.to_owned())
                        .and_then(|installed| installed.runner.front()),
                    StageKind::Opt(settings) => opt().and_then(|r| r.opt(settings.to_vec())),
                };
                fresh.and_then(|front| none.insert(front).run(job, serve))
            }
        };
        if ran.is_ok() {
            match &self.session.kind {
                StageKind::Front => hd_base::work::add(Counter::StageJobs, 1),
                StageKind::Opt(_) => {
                    hd_base::work::add(Counter::StageCalls, 1);
                    hd_base::work::add(Counter::StageOptJobs, 1);
                }
            }
        }
        ran.map_err(|why| {
            let bug = bug(&why);
            self.session.lock().failed.get_or_insert(bug).clone()
        })
    }

    /// What module text `text`, of file `path`, holds, whose parse this
    /// instance keeps for the unit's resolution. `HD_WORK`'s `stage_jobs`
    /// counts the stage's jobs, and `stage_parses` the files parsed.
    ///
    /// # Errors
    /// A stage that is not installed, fails, or gives columns that do not
    /// make a syntax, is a compiler bug: the caller records the stop at
    /// [`Stage::Parse`] (`report_stop`).
    pub(crate) fn file(&mut self, text: &str, path: &str) -> Result<File, NotImplemented> {
        let job = format!("syntax {:032x}", hash128(text.as_bytes()).0).into_bytes();
        let bug = |why: &str| {
            NotImplemented::bug(
                Stage::Parse,
                format!("the front stage failed on {path}: {why}"),
            )
        };
        let [columns, ..] = self.run(job, &mut |_| source(text), bug)?;
        File::of(
            crate::u32_of(text.len()),
            columns.ok_or_else(|| bug(NOTHING))?,
        )
        .map_err(|e| bug(&e.0))
    }

    /// What `job` answers, a job of the run's loop or the loop itself
    /// (`selfhost/src/front/coordinator.hd`), whose failure `bug` words.
    ///
    /// # Errors
    /// As [`Self::file`]'s.
    pub(crate) fn does(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        bug: impl Fn(&str) -> NotImplemented,
    ) -> Result<Vec<u8>, NotImplemented> {
        let [answer, ..] = self.run(job, serve, &bug)?;
        answer.ok_or_else(|| bug(NOTHING))
    }

    /// What the templates of a module ask of the members of a tuple or a
    /// union, keyed by template path hash, for `job`, of the module at `path`.
    ///
    /// # Errors
    /// As [`Self::file`]'s.
    pub(crate) fn plans(
        &mut self,
        path: &str,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> hd_base::StageResult<Vec<(Hash128, Arc<[u8]>)>> {
        let bug = |why: &str| {
            let what = format!("the front stage failed on the bodies of {path}: {why}");
            NotImplemented::bug(Stage::Body, what)
        };
        let answer = self.does(job, serve, bug)?;
        let mut r = hd_base::wire::Reader::new(&answer);
        let read_err = || bug("its answer does not read");
        let count = r.count();
        let mut hashes = Vec::with_capacity(count);
        for _ in 0..count {
            let (parent, kind, seg) = (r.u32(), r.u8(), r.str());
            if kind >= 8 {
                return Err(read_err());
            }
            let ph = if parent == crate::tir::NONE {
                Hash128(0)
            } else {
                *hashes.get(parent as usize).ok_or_else(read_err)?
            };
            hashes.push(crate::checked::child_path_hash(ph, kind, seg));
        }
        for _ in 0..r.count() {
            r.blob();
        }
        for _ in 0..r.count() {
            r.u8();
            let words = r.count();
            r.skip(words.checked_mul(4).ok_or_else(read_err)?);
        }
        let mut out = Vec::new();
        for _ in 0..r.count() {
            let Some(&h) = hashes.get(r.u32() as usize) else {
                return Err(read_err());
            };
            out.push((h, r.blob().into()));
        }
        (r.ok() && r.at_end()).then_some(out).ok_or_else(read_err)
    }
}

impl Session {
    /// At most `most` front-stage instances, for a run on that many threads.
    pub(crate) fn holding(most: usize) -> Session {
        Session {
            kind: StageKind::Front,
            instances: Mutex::default(),
            freed: Condvar::new(),
            most: most.max(1),
        }
    }

    /// At most `most` optimizer-stage instances started with `settings`.
    pub(crate) fn holding_opt(most: usize, settings: Arc<[u8]>) -> Session {
        Session {
            kind: StageKind::Opt(settings),
            instances: Mutex::default(),
            freed: Condvar::new(),
            most: most.max(1),
        }
    }

    /// A single-instance session of the same stage kind (for a coordinator).
    pub(crate) fn single(&self) -> Session {
        Session {
            kind: self.kind.clone(),
            instances: Mutex::default(),
            freed: Condvar::new(),
            most: 1,
        }
    }

    /// When `e` is the failure that ended the run's work, which every later
    /// job gives its caller too: whether this is the first call about it,
    /// to report it once.
    pub(crate) fn ended_by(&self, e: &NotImplemented) -> Option<bool> {
        let mut instances = self.lock();
        let failed = instances.failed.as_ref()?;
        (failed.what == e.what).then(|| !std::mem::replace(&mut instances.told, true))
    }

    /// Ends the instances that wait, once the run asks them nothing more: the
    /// next step then has their memory. A job after this starts a new one.
    pub(crate) fn end(&self) {
        let fronts = |instances: &mut Instances| -> Vec<_> {
            let all = instances.all.iter_mut();
            all.filter_map(|instance| instance.front.take()).collect()
        };
        // Their heaps go after the lock does.
        drop(fronts(&mut self.lock()));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Instances> {
        self.instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// An instance for a job: the one this thread had last, else the first free
    /// one, else a new one. It waits only when the run holds as many as it may
    /// and all of them work. cost: a look at each instance per job.
    ///
    /// # Errors
    /// An instance failed, or this thread answers a job's request now.
    pub(crate) fn hold(&self) -> Result<Held<'_>, NotImplemented> {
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
            let own = instances.all.iter().position(|i| i.served == Some(here));
            let at = (own.into_iter())
                .chain(0..instances.all.len())
                .find(|at| instances.all[*at].serving.is_none())
                .or_else(|| {
                    (instances.all.len() < self.most).then(|| {
                        instances.all.push(Instance::default());
                        instances.all.len() - 1
                    })
                });
            if let Some(at) = at {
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

/// Gives `hd_base::syntax` what finds modules and reads names. `hd` installed its
/// own before this one, which the page keeps.
fn install_lexer() {
    hd_base::syntax::install_lexer(hd_base::syntax::Lexer {
        modules: |job, ask| TEXTS.modules(job, ask),
        reports: |job, ask| TEXTS.reports(job, ask),
        places: |job, ask| TEXTS.places(job, ask),
    });
}

static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| {
    let installed = installed().ok_or(NOT_INSTALLED)?;
    installed.runner.tool(hd_stages::Program::Lex)
});

/// The file `text`, from an instance of its own.
///
/// # Errors
/// The stage failed, a compiler bug.
pub fn file(text: &str) -> Result<File, String> {
    let session = Session::default();
    let mut held = session.hold().map_err(|stop| stop.what)?;
    held.file(text, "a text").map_err(|stop| stop.what)
}

/// The answer to the standalone front stage's `source` request (`syntax KEY`).
fn source(text: &str) -> Vec<u8> {
    hd_base::work::add(Counter::StageParses, 1);
    let mut answer = Vec::with_capacity(text.len() + 1);
    answer.extend_from_slice(text.as_bytes());
    answer.push(0);
    answer
}

/// What a job asks of the code stage, its last byte
/// (`selfhost/src/bin/code_stage.hd`).
#[derive(Clone, Copy)]
pub(crate) enum Asked {
    /// The module of a program.
    Link = 1,
    /// Some of a link's units.
    Units = 2,
    /// A part of a link's functions.
    Part = 3,
}

/// What runs the code stage.
///
/// # Errors
/// A client installed no stage.
pub(crate) fn code() -> Result<&'static dyn StageRunner, String> {
    Ok(&*installed().ok_or(NOT_INSTALLED)?.runner)
}

/// The answer of `stage`, an instance of the code stage, to `job`; `serve`
/// answers what it asks meanwhile.
pub(crate) fn answer(
    stage: &mut dyn Front,
    asked: Asked,
    mut job: Vec<u8>,
    serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> Result<Vec<u8>, String> {
    // A request of 80 MB would grow to 160.
    job.reserve_exact(1);
    job.push(asked as u8);
    let [answer, rest @ ..] = stage.run(job, serve)?;
    hd_base::work::add(Counter::StageCalls, 1);
    if rest.iter().any(Option::is_some) {
        return Err("it gave a column that is not its answer".to_owned());
    }
    answer.ok_or_else(|| "it gave no answer".to_owned())
}

/// The instances of the code stage that take parts of one link's work, each on
/// a thread of the task's (`selfhost/src/wasm_opt/parts.hd`): rustc's
/// `CodegenContext` hands modules to its threads the same way, but an
/// instance's heap is its own, so what crosses is written out.
pub(crate) struct Crew<'a> {
    runner: &'a dyn StageRunner,
    /// Each starts at its first job.
    members: Vec<Mutex<Option<Box<dyn Front>>>>,
}

impl<'a> Crew<'a> {
    pub(crate) fn new(runner: &'a dyn StageRunner, members: usize) -> Self {
        Crew {
            runner,
            members: (0..members).map(|_| Mutex::default()).collect(),
        }
    }

    /// The members' answers, one after another, to `jobs`, a list of one job
    /// for each of the first ones: its bytes, and its holes, which the units'
    /// bytes `kept` fill.
    ///
    /// cost: two copies of each job and each answer. What a job takes of the
    /// units is copied on its member's thread, as the jobs hold most of them.
    pub(crate) fn run(&self, jobs: &[u8], kept: &UnitBytes) -> Result<Vec<u8>, String> {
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
        let answers = crate::sched::par_map(&jobs, |(member, job, holes)| {
            let job = filled(job, holes, kept).ok_or_else(form)?;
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
/// `kept` (`Hole` of `selfhost/src/wasm_opt/stored.hd`).
fn filled(job: &[u8], holes: &[[u32; 3]], kept: &UnitBytes) -> Option<Vec<u8>> {
    let whole = holes.iter().map(|&[_, _, len]| len as usize).sum::<usize>();
    let mut out = Vec::with_capacity(job.len() + whole + 1);
    let mut done = 0;
    for &[at, from, len] in holes {
        let (at, from) = (at as usize, from as usize);
        out.extend_from_slice(job.get(done..at)?);
        out.extend_from_slice(kept.get(from, len as usize)?);
        done = at;
    }
    out.extend_from_slice(job.get(done..)?);
    Some(out)
}

/// The answers of one crew of `members` instances of `runner`'s code stage to
/// each of `lists`, one list of jobs after another, whose holes `kept` fills.
#[cfg(feature = "testing")]
#[must_use]
pub fn crew_answers(
    runner: &dyn StageRunner,
    members: usize,
    kept: &[u8],
    lists: &[Vec<u8>],
) -> Vec<Result<Vec<u8>, String>> {
    let crew = Crew::new(runner, members);
    let mut units = UnitBytes::default();
    units.made(kept.len(), kept.to_vec());
    lists.iter().map(|jobs| crew.run(jobs, &units)).collect()
}

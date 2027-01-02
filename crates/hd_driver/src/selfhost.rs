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
//! the compiler's identity in the toolchain keys of what they make
//! ([`identity`], [`crate::toolchains`]), so no result of one build of a stage
//! is read back as another's. The last release built the front stage, and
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

use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use hd_base::Hash128;
use hd_base::work::Counter;

use crate::Bug;

pub use hd_stages::{Front, StageRunner, UnitColumns};

/// A stage beside the front one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ported {
    /// The unified compilation driver (`selfhost/src/bin/driver_stage.hd`).
    Driver,
    /// The optimizer and the ownership passes, which have no Rust
    /// implementation: an instance's body in; the body its passes make out.
    Opt,
    /// The emission and the link, which have no Rust implementation: a
    /// collected program in (`selfhost/src/link/program.hd`), its module out.
    Code,
}

impl Ported {
    /// The name that the `selfhost/` package uses.
    fn name(self) -> &'static str {
        match self {
            Ported::Driver => "driver",
            Ported::Opt => "opt",
            Ported::Code => "code",
        }
    }
}

struct Installed {
    runner: Arc<dyn StageRunner>,
    opt: bool,
    /// Each stage's name and key, in the order in which the stages read each
    /// other's results, and where the part that ends with each [`Until`] ends.
    identity: String,
    ends: [usize; 3],
}

/// The last stage of a part of the compiler's identity: its results are made
/// by it and the stages before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Until {
    /// The driver, which asks each stage, and the front stage.
    Front,
    /// The optimizer's too.
    Opt,
    /// All of them.
    Code,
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
    Ok(())
}

fn installs(
    runner: Arc<dyn StageRunner>,
    front: Hash128,
    stages: &[(Ported, Hash128)],
) -> Installed {
    let mut identity = "selfhost".to_owned();
    let mut then = |name: &str, key: Option<Hash128>| {
        if let Some(key) = key {
            let _ = write!(identity, " {name}={:032x}", key.0);
        }
        identity.len()
    };
    let key = |stage| {
        stages
            .iter()
            .find(|(s, _)| *s == stage)
            .map(|(_, key)| *key)
    };
    then(Ported::Driver.name(), key(Ported::Driver));
    let ends = [
        then("front", Some(front)),
        then(Ported::Opt.name(), key(Ported::Opt)),
        then(Ported::Code.name(), key(Ported::Code)),
    ];
    let selected = |stage| stages.iter().any(|(s, _)| *s == stage);
    Installed {
        runner,
        opt: selected(Ported::Opt),
        identity,
        ends,
    }
}

/// The stages this process runs. A test build, whose tests call the driver
/// with nothing selected, takes the embedded stages, which the first job of
/// each starts ([`embedded`]).
fn installed() -> Option<&'static Installed> {
    INSTALLED.get()
}

/// The part of the compiler's identity of the stages up to `until`, when any
/// runs.
#[must_use]
pub(crate) fn identity(until: Until) -> Option<&'static str> {
    installed().and_then(|i| i.identity.get(..i.ends[until as usize]))
}

/// What runs the optimizer's stage.
///
/// # Errors
/// A client installed no stage, or none that optimizes.
pub(crate) fn opt() -> Result<&'static dyn StageRunner, String> {
    let installed = installed().filter(|i| i.opt);
    Ok(&*installed.ok_or(NOT_INSTALLED)?.runner)
}

#[derive(Clone)]
enum StageKind {
    Driver,
    Front,
    Opt(Arc<[u8]>),
    Code,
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
    failed: Option<Bug>,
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
        bug: impl FnOnce(&str) -> Bug,
    ) -> Result<UnitColumns, Bug> {
        let ran = match &mut self.front {
            Some(front) => front.run(job, serve),
            none => {
                let fresh = match &self.session.kind {
                    StageKind::Driver => installed()
                        .ok_or_else(|| NOT_INSTALLED.to_owned())
                        .and_then(|installed| installed.runner.tool(hd_stages::Program::Driver)),
                    StageKind::Front => installed()
                        .ok_or_else(|| NOT_INSTALLED.to_owned())
                        .and_then(|installed| installed.runner.front()),
                    StageKind::Opt(settings) => opt().and_then(|r| r.opt(settings.to_vec())),
                    StageKind::Code => code().and_then(StageRunner::code),
                };
                fresh.and_then(|front| none.insert(front).run(job, serve))
            }
        };
        if ran.is_ok() {
            match &self.session.kind {
                StageKind::Driver => {}
                StageKind::Front => hd_base::work::add(Counter::StageJobs, 1),
                StageKind::Opt(_) => {
                    hd_base::work::add(Counter::StageCalls, 1);
                    hd_base::work::add(Counter::StageOptJobs, 1);
                }
                StageKind::Code => hd_base::work::add(Counter::StageCalls, 1),
            }
        }
        ran.map_err(|why| {
            let bug = bug(&why);
            self.session.lock().failed.get_or_insert(bug).clone()
        })
    }

    /// What `job` answers, a job of the run's loop or the loop itself
    /// (`selfhost/src/front/coordinator.hd`), whose failure `bug` words.
    ///
    /// # Errors
    /// The stage failed, which `bug` words, and no later job of the run starts.
    pub(crate) fn does(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
        bug: impl Fn(&str) -> Bug,
    ) -> Result<Vec<u8>, Bug> {
        let [answer, rest @ ..] = self.run(job, serve, &bug)?;
        if rest.iter().any(Option::is_some) {
            return Err(bug("it gave a column that is not its answer"));
        }
        answer.ok_or_else(|| bug(NOTHING))
    }
}

impl Session {
    /// Human-readable stage label for diagnostics (`"driver"`, `"front"`,
    /// `"opt"`, `"code"`).
    pub(crate) fn label(&self) -> &'static str {
        match &self.kind {
            StageKind::Driver => "driver",
            StageKind::Front => "front",
            StageKind::Opt(_) => "opt",
            StageKind::Code => "code",
        }
    }

    /// At most `most` driver-stage instances.
    pub(crate) fn holding_driver(most: usize) -> Session {
        Session {
            kind: StageKind::Driver,
            instances: Mutex::default(),
            freed: Condvar::new(),
            most: most.max(1),
        }
    }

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

    /// At most `most` code-stage instances.
    pub(crate) fn holding_code(most: usize) -> Session {
        Session {
            kind: StageKind::Code,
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
    pub(crate) fn hold(&self) -> Result<Held<'_>, Bug> {
        let here = std::thread::current().id();
        let mut instances = self.lock();
        loop {
            if let Some(failed) = &instances.failed {
                return Err(failed.clone());
            }
            if instances.all.iter().any(|i| i.serving == Some(here)) {
                let what = "an answer to the front stage asked it for another job";
                return Err(Bug::new("UnitIface", what.to_owned()));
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

/// What runs the code stage.
///
/// # Errors
/// A client installed no stage.
pub(crate) fn code() -> Result<&'static dyn StageRunner, String> {
    Ok(&*installed().ok_or(NOT_INSTALLED)?.runner)
}

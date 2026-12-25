//! Ported stages (#3389, the stage-by-stage port of #3384): a compiler
//! stage written in hd, run in place of the Rust stage it replaces. The
//! parser is one, and the only parser there is.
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
//! and the other way round. The last release built the syntax stage, and
//! that one parses the others while this compiler builds them
//! ([`install_first`]), as a bootstrap's stage 0 builds its stage 1.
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
//! A stage declines what it has no result for, and a Rust stage takes it
//! where there is one ([`Ported::alone`]), so a stage can be ported, and
//! switched on, one part at a time. Tools that parse text outside the
//! pipeline (import hints, docs, the language server) call
//! `hd_syntax::parse`, which runs the same stage.

use std::fmt::Write as _;

use hd_base::{NotImplemented, Stage};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;

use hd_base::Hash128;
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
    pub const ALL: [Ported; 5] = [
        Ported::Syntax,
        Ported::Resolve,
        Ported::Check,
        Ported::Opt,
        Ported::Code,
    ];

    /// Whether this build leaves the stage's Rust implementation out: the
    /// ported one then always runs.
    #[must_use]
    pub fn alone(self) -> bool {
        match self {
            Ported::Syntax => true,
            Ported::Resolve => !cfg!(feature = "rust-resolve"),
            Ported::Opt => true,
            // The Rust checker takes the bodies the stage leaves out.
            Ported::Check => false,
            Ported::Code => true,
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
    syntax: bool,
    resolve: bool,
    check: bool,
    opt: bool,
    identity: String,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// What runs until [`INSTALLED`] is set ([`install_first`]).
static FIRST: OnceLock<Installed> = OnceLock::new();

/// Selects `stages` for the rest of the process, each with the key of its
/// build (its image's input hash), run by `runner`. Refused when stages
/// are already installed.
pub fn install(runner: Arc<dyn StageRunner>, stages: &[(Ported, Hash128)]) -> Result<(), String> {
    INSTALLED
        .set(installs(runner, stages))
        .map_err(|_| "ported stages are already selected for this process".to_owned())?;
    install_syntax();
    Ok(())
}

/// Selects `stages`, those this build has no Rust implementation of, until
/// [`install`] selects others, whose programs they build: each one's key
/// holds theirs ([`identity`]). The arguments are [`install`]'s.
///
/// # Errors
/// Stages are already selected.
pub fn install_first(
    runner: Arc<dyn StageRunner>,
    stages: &[(Ported, Hash128)],
) -> Result<(), String> {
    let first = installs(runner, stages);
    if INSTALLED.get().is_some() || FIRST.set(first).is_err() {
        return Err("ported stages are already selected for this process".to_owned());
    }
    install_syntax();
    Ok(())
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
        identity,
    }
}

/// The stages this process runs. A test build, whose tests call the driver
/// with nothing selected, takes the embedded stages it has no Rust
/// implementation of on Node processes: `node` on PATH, started by the first
/// job.
fn installed() -> Option<&'static Installed> {
    if let Some(installed) = INSTALLED.get() {
        return Some(installed);
    }
    #[cfg(feature = "testing")]
    FIRST.get_or_init(|| {
        hd_stages::testing::install_parser();
        let embedded = hd_stages::testing::embedded();
        let stages = [
            (Ported::Syntax, embedded.syntax),
            (Ported::Opt, embedded.opt),
            (Ported::Code, embedded.code),
        ];
        installs(Arc::clone(&embedded.runner) as _, &stages)
    });
    FIRST.get()
}

/// The ported stages' part of the compiler's identity, when any runs.
pub(crate) fn identity() -> Option<&'static str> {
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
        let ran = front.run(job, given, &mut words(serve));
        *serving() = None;
        hd_base::work::add(Counter::StageCalls, u64::from(ran.is_ok()));
        ran
    }

    /// The syntax of module text `text`, of file `path`. The front stage
    /// gives it when it runs, and keeps the parse for the unit's
    /// resolution; else the syntax stage does. `HD_WORK`'s `stage_calls`
    /// counts the calls, `stage_parses` the files parsed, and
    /// `stage_declined` those declined.
    ///
    /// # Errors
    /// A stage that is not installed, fails, declines the file (it gives no
    /// column), or gives columns that do not make a syntax, is a compiler
    /// bug: the caller records the stop at [`Stage::Parse`] (`report_stop`).
    pub(crate) fn syntax(&self, text: &Arc<str>, path: &str) -> Result<Syntax, NotImplemented> {
        let none = |why| no_result(Ported::Syntax, Stage::Parse, path, why);
        let installed = (installed().filter(|i| i.syntax)).ok_or_else(|| none(NOT_INSTALLED))?;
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
            hd_base::work::add(Counter::StageParses, u64::from(ran.is_ok()));
            ran
        };
        let ported = ported.map_err(|why| {
            NotImplemented::bug(
                Stage::Parse,
                format!("the ported `syntax` stage failed on {path}: {why}"),
            )
        })?;
        ported.ok_or_else(|| {
            hd_base::work::add(Counter::StageDeclined, 1);
            none(DECLINED)
        })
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
            let ran = stage.and_then(|mut stage| stage.run(bundle(), columns, &mut words(serve)));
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

/// The stop of a resolve stage that failed on the unit at `path`.
pub(crate) fn resolve_bug(path: &str, why: &str) -> NotImplemented {
    NotImplemented::bug(
        Stage::UnitIface,
        format!("the ported `resolve` stage failed on unit {path}: {why}"),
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

/// The units that `request` asks for, from an instance of the code stage.
///
/// cost: one copy of the request and one of the answer.
fn units(request: Vec<u8>) -> Result<Vec<u8>, String> {
    let installed = installed().ok_or(NOT_INSTALLED)?;
    let mut stage = installed.runner.code()?;
    let units = answer(&mut *stage, Asked::Units, request, &mut |_| Vec::new())?;
    hd_base::work::add(Counter::StageCalls, 1);
    Ok(units)
}

/// The module that `request` asks for. The instance that links gives parts of
/// its functions to a [`Crew`] of others.
///
/// cost: one copy of the request and one of the answer, besides the crew's.
fn module(mut request: Vec<u8>) -> Result<Vec<u8>, String> {
    let installed = installed().ok_or(NOT_INSTALLED)?;
    let mut stage = installed.runner.code()?;
    let threads = hd_sched::map_width();
    // Two members a thread, so that a slow core leaves no thread idle for
    // long. Alone, the instance that links does the work itself.
    let members = if threads == 1 { 1 } else { 2 * threads };
    let mut crew = Crew::new(&*installed.runner, members);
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
    /// Each starts at its first job.
    members: Vec<Mutex<Option<Box<dyn Front>>>>,
    failed: Option<String>,
}

impl<'a> Crew<'a> {
    fn new(runner: &'a dyn StageRunner, members: usize) -> Self {
        Crew {
            runner,
            members: (0..members).map(|_| Mutex::default()).collect(),
            failed: None,
        }
    }

    /// The members' answers, one after another, to `jobs`, a list of one job
    /// for each of the first ones.
    ///
    /// cost: two copies of each job and each answer.
    fn run(&self, jobs: &[u8]) -> Result<Vec<u8>, String> {
        let mut r = hd_base::wire::Reader::new(jobs);
        let n = r.count();
        let jobs: Vec<_> = (self.members.iter().take(n))
            .map(|member| (member, r.blob()))
            .collect();
        if !r.ok() || jobs.len() != n {
            return Err("it asks for a crew in another form".to_owned());
        }
        let answers = hd_sched::par_map(&jobs, |(member, job)| {
            let _span =
                hd_base::trace::span("phase", || format!("link: a part, {} bytes", job.len()));
            let mut member = member.lock().unwrap_or_else(PoisonError::into_inner);
            let stage = match &mut *member {
                Some(stage) => stage,
                none => none.insert(self.runner.code()?),
            };
            answer(&mut **stage, Asked::Part, job.to_vec(), &mut |_| Vec::new())
        });
        Ok(answers.into_iter().collect::<Result<Vec<_>, _>>()?.concat())
    }
}

/// The answers of one crew of `members` instances of `runner`'s code stage to
/// each of `lists`, one list of jobs after another.
#[cfg(feature = "testing")]
#[must_use]
pub fn crew_answers(
    runner: &dyn StageRunner,
    members: usize,
    lists: &[Vec<u8>],
) -> Vec<Result<Vec<u8>, String>> {
    let crew = Crew::new(runner, members);
    lists.iter().map(|jobs| crew.run(jobs)).collect()
}

/// What a link of this run asks the code stage for its units and its module
/// ([`hd_wasm::ported`]). It holds the
/// run's tables, which write a request and read an answer.
pub(crate) struct Emit<'a> {
    pub(crate) pool: &'a hd_types::InternPool,
    pub(crate) paths: &'a hd_intern::PathTable,
    pub(crate) syms: &'a hd_intern::ShardedInterner,
}

impl hd_wasm::ported::Emitter for Emit<'_> {
    /// cost: one encoding of the request and one read of the answer;
    /// `HD_WORK`'s `stage_units` counts the units.
    fn emit(
        &self,
        link: &hd_wasm::ported::Link<'_>,
    ) -> hd_base::StageResult<Vec<Result<hd_wasm::ported::Unit, String>>> {
        let bug = |why: String| {
            NotImplemented::bug(
                Stage::Emit,
                format!("the ported `code` stage failed: {why}"),
            )
        };
        let mut request = link.encode(self.pool, self.paths, self.syms)?;
        let bytes = std::mem::take(&mut request.bytes);
        hd_layout::replay::requested(&bytes);
        let answer = self::units(bytes).map_err(bug)?;
        let mut units =
            hd_wasm::ported::read_units(&answer, link, self.pool, self.paths, self.syms)?;
        request.settle(&mut units);
        hd_base::work::add(Counter::StageUnits, units.len() as u64);
        Ok(units)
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

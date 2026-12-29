//! The durable stage (`selfhost/src/durable`), an hd program: the engine of a
//! durable run, and the directory that holds it
//! (`docs/compiler/durable-runs.md`). Each job is a question of the host or of
//! the command, and `selfhost/src/durable/jobs.hd` has the table of them. What
//! is here carries the bytes, and decides nothing.
//!
//! cost: a job copies its operands into the stage and its answer out, about a
//! microsecond, beside the sync of tens to thousands that a recorded call waits
//! for. A call that the engine does not record makes no job but the first of
//! its import.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_run::durable::files::{self, Machine};
use hd_run::durable::{
    Before, Call, Diverged, End, Engine, Panic, Part, Probe, Repair, Repairs, RunConfig, Step,
    Ticket, Waited,
};
use hd_run::{Consent, Grants, Limit};

use crate::Front;
use crate::host_abi::answer;

pub mod session;

const START: u8 = 1;
const LIST: u8 = 2;
const CANCEL: u8 = 3;
const PINNED: u8 = 4;
const OPEN: u8 = 5;
const GO_ON: u8 = 6;
const REPAIRS: u8 = 7;
const SITE: u8 = 8;
const BEFORE: u8 = 9;
const AFTER: u8 = 10;
const PANICKED: u8 = 11;
const WAKE: u8 = 12;
const CANCELLED: u8 = 13;
const END: u8 = 14;
const WAITED: u8 = 15;
const ENDED_EARLY: u8 = 16;
const STEP: u8 = 17;
const ROWS: u8 = 18;

/// The clocks at one moment, in nanoseconds: the wall clock since the Unix
/// epoch, and a monotonic one since a fixed moment of this process.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub wall: u64,
    pub monotonic: u64,
}

pub type Clocks = Box<dyn FnMut() -> Now + Send>;

fn system_clocks() -> Clocks {
    let nanos = |d: std::time::Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
    let start = std::time::Instant::now();
    Box::new(move || Now {
        wall: nanos(std::time::UNIX_EPOCH.elapsed().unwrap_or_default()),
        monotonic: nanos(start.elapsed()),
    })
}

/// Why a run cannot be published, opened or cancelled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No run has this id.
    Missing,
    Because(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::Missing => "no run has this id",
            Refused::Because(why) => why,
        })
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused::Because(why)
    }
}

impl From<io::Error> for Refused {
    fn from(why: io::Error) -> Refused {
        Refused::Because(why.to_string())
    }
}

/// The host of a job that reaches none.
struct NoHost;

impl Probe for NoHost {
    fn probe(&mut self, module: &str, name: &str, _args: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other(format!("no host has `{module}` `{name}`")))
    }
}

/// An instance of the stage and the machine it works on: for one run, or for
/// the runs of a directory. Dropping it gives a run's lock back.
pub struct Durable {
    stage: Box<dyn Front>,
    machine: Box<dyn Machine>,
    clocks: Clocks,
}

/// The engine of a run, as a host holds it.
pub type Shared = Arc<Mutex<dyn Engine>>;

fn unreadable() -> io::Error {
    io::Error::other("the `durable` stage: its answer does not read")
}

fn flag(r: &mut Reader<'_>) -> bool {
    r.u8() == 1
}

fn maybe<'a, T>(r: &mut Reader<'a>, read: impl FnOnce(&mut Reader<'a>) -> T) -> Option<T> {
    flag(r).then(|| read(r))
}

fn text(r: &mut Reader<'_>) -> String {
    r.str().to_owned()
}

fn texts(r: &mut Reader<'_>) -> Vec<String> {
    (0..r.count()).map(|_| text(r)).collect()
}

fn put_texts(w: &mut Writer, texts: &[String]) {
    w.len_of(texts);
    for text in texts {
        w.str(text);
    }
}

fn put_maybe(w: &mut Writer, text: Option<&str>) {
    w.u8(text.is_some().into());
    if let Some(text) = text {
        w.str(text);
    }
}

fn put_config(w: &mut Writer, config: &RunConfig) {
    put_texts(w, &config.providers);
    w.str(&config.program);
    w.str(&config.profile);
    w.str(&config.engine);
    let limits: Vec<_> = config.grants.limits().collect();
    w.len_of(&limits);
    for (key, limit) in limits {
        w.str(key);
        match limit {
            Limit::Deny => w.u8(0),
            Limit::Entries(entries) => {
                w.u8(1);
                put_texts(w, entries);
            }
        }
    }
    let consent: Vec<_> = config.grants.consent.entries().collect();
    w.len_of(&consent);
    for (key, consents) in consent {
        w.str(key);
        w.u8(consents.into());
    }
    w.u8(config.time_limit_ms.is_some().into());
    if let Some(limit) = config.time_limit_ms {
        w.u64(limit);
    }
    put_texts(w, &config.args);
    w.str(&config.cwd);
    put_maybe(w, config.package.as_deref());
    put_maybe(w, config.entry.as_deref());
}

fn config(r: &mut Reader<'_>) -> RunConfig {
    let providers = texts(r);
    let program = text(r);
    let profile = text(r);
    let engine = text(r);
    let limits: Vec<_> = (0..r.count())
        .map(|_| (text(r), maybe(r, texts).map_or(Limit::Deny, Limit::Entries)))
        .collect();
    let mut grants = Grants::with_limits(limits);
    grants.consent = (0..r.count())
        .map(|_| (text(r), flag(r)))
        .collect::<Consent>();
    RunConfig {
        providers,
        program,
        profile,
        engine,
        grants,
        time_limit_ms: maybe(r, Reader::u64),
        args: texts(r),
        cwd: text(r),
        package: maybe(r, text),
        entry: maybe(r, text),
    }
}

fn panic(r: &mut Reader<'_>) -> Panic {
    Panic {
        category: text(r),
        message: text(r),
    }
}

fn put_panic(w: &mut Writer, panic: &Panic) {
    w.str(&panic.category);
    w.str(&panic.message);
}

fn refusal(r: &mut Reader<'_>) -> Result<(), Refused> {
    match r.u8() {
        0 => Ok(()),
        1 => Err(Refused::Missing),
        _ => Err(Refused::Because(text(r))),
    }
}

fn job(kind: u8) -> Writer {
    Writer { bytes: vec![kind] }
}

fn named(kind: u8, root: &str, id: &str) -> Writer {
    let mut w = job(kind);
    w.str(root);
    w.str(id);
    w
}

impl Durable {
    #[must_use]
    pub fn new(stage: Box<dyn Front>, machine: Box<dyn Machine>) -> Durable {
        Durable::timed(stage, machine, system_clocks())
    }

    /// One whose runs read `clocks`.
    #[must_use]
    pub fn timed(stage: Box<dyn Front>, machine: Box<dyn Machine>, clocks: Clocks) -> Durable {
        Durable {
            stage,
            machine,
            clocks,
        }
    }

    /// The answer to `job`, whose probes `probe` serves.
    fn ask(&mut self, job: Writer, probe: &mut dyn Probe) -> io::Result<Vec<u8>> {
        let machine = &mut *self.machine;
        let mut serve = |request: &[u8]| match request.split_first() {
            Some((&files::PROBE, call)) => {
                let mut r = Reader::new(call);
                files::answer(probe.probe(r.str(), r.str(), r.rest()))
            }
            _ => machine.serve(request),
        };
        answer(&mut *self.stage, job.bytes, &mut serve).map_err(io::Error::other)
    }

    /// What `read` reads in the answer to `job`.
    fn told<T>(
        &mut self,
        job: Writer,
        probe: &mut dyn Probe,
        read: impl FnOnce(&mut Reader<'_>) -> T,
    ) -> io::Result<T> {
        let answer = self.ask(job, probe)?;
        let mut r = Reader::new(&answer);
        let told = read(&mut r);
        (r.ok() && r.at_end())
            .then_some(told)
            .ok_or_else(unreadable)
    }

    fn timed_job(&mut self, kind: u8) -> Writer {
        let now = (self.clocks)();
        let mut w = job(kind);
        w.u64(now.wall);
        w.u64(now.monotonic);
        w
    }

    /// The runs of the directory `root`, in the bytes that the command reads
    /// (`selfhost/src/command/compile.hd`).
    ///
    /// # Errors
    /// The directory cannot be read, or the stage failed.
    pub fn list(&mut self, root: &str) -> io::Result<Vec<u8>> {
        let mut w = job(LIST);
        w.str(root);
        self.ask(w, &mut NoHost)
    }

    /// Marks the run `id` cancelled, and gives its refusal in the bytes that
    /// the command reads.
    ///
    /// # Errors
    /// The id is malformed, or the stage failed.
    pub fn cancel(&mut self, root: &str, id: &str) -> io::Result<Vec<u8>> {
        self.ask(named(CANCEL, root, id), &mut NoHost)
    }

    /// What the run `id` pins and the file of its program, or none for a run
    /// that a resume refuses.
    ///
    /// # Errors
    /// The id is malformed, or the stage failed.
    pub fn pinned(&mut self, root: &str, id: &str) -> io::Result<Option<(RunConfig, String)>> {
        self.told(named(PINNED, root, id), &mut NoHost, |r| {
            maybe(r, |r| (config(r), text(r)))
        })
    }

    /// Publishes a run of `program` in the directory `root`, and gives its id
    /// and its engine.
    ///
    /// # Errors
    /// Why the run cannot be published.
    ///
    /// cost: one hash and one durable write of the program.
    pub fn start(
        mut self,
        root: &str,
        program: Vec<u8>,
        config: &RunConfig,
    ) -> Result<(String, Shared), Refused> {
        let mut w = self.timed_job(START);
        w.str(root);
        w.u32(std::process::id());
        w.hash(hd_base::hash128(&program));
        put_config(&mut w, config);
        *self.machine.program() = program;
        let id = self.told(w, &mut NoHost, |r| refusal(r).map(|()| text(r)))??;
        *self.machine.program() = Vec::new();
        Ok((id, self.engine(false)))
    }

    /// Opens the stopped run `id` to go on, and gives what it pins.
    /// [`Self::program`] has its program from now on.
    ///
    /// # Errors
    /// Why the run cannot go on.
    pub fn open(&mut self, root: &str, id: &str) -> Result<RunConfig, Refused> {
        self.told(named(OPEN, root, id), &mut NoHost, |r| {
            refusal(r).map(|()| config(r))
        })?
    }

    pub fn program(&mut self) -> &mut Vec<u8> {
        self.machine.program()
    }

    /// The engine of the run that [`Self::open`] opened, for a program that
    /// the package hosts `providers` serve, or that nothing serves, and why.
    ///
    /// # Errors
    /// Why the run cannot go on.
    pub fn go_on(mut self, providers: Result<Vec<String>, String>) -> Result<Shared, Refused> {
        let mut w = self.timed_job(GO_ON);
        w.u8(providers.is_err().into());
        match providers {
            Ok(providers) => put_texts(&mut w, &providers),
            Err(why) => w.str(&why),
        }
        let replaying = self.told(w, &mut NoHost, |r| refusal(r).map(|()| flag(r)))??;
        Ok(self.engine(replaying))
    }

    fn engine(self, replaying: bool) -> Shared {
        Arc::new(Mutex::new(Instance {
            replaying,
            ..Instance::new(Arc::new(Mutex::new(self)), MAIN)
        }))
    }

    /// The rows of the run `id`, for a host's tests.
    ///
    /// # Errors
    /// The journal does not read, or the stage failed.
    pub fn rows(&mut self, root: &str, id: &str) -> io::Result<Vec<Row>> {
        let answer = self.ask(named(ROWS, root, id), &mut NoHost)?;
        let mut r = Reader::new(&answer);
        let mut rows = Vec::new();
        while r.ok() && !r.at_end() {
            rows.push(Row {
                kind: Kind::ALL.get(usize::from(r.u8())).copied(),
                end: r.u64(),
                op: r.u64(),
                module: text(&mut r),
                name: text(&mut r),
                bytes: r.blob().to_vec(),
                probes: maybe(&mut r, |r| r.blob().to_vec()),
                handles: (0..r.count()).map(|_| r.u32()).collect(),
            });
        }
        r.ok().then_some(rows).ok_or_else(unreadable)
    }
}

/// The kind of a journal's row, by its byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Header,
    Intent,
    Result,
    Abort,
    Wake,
    Cancel,
    StepBegin,
    StepEnd,
    End,
    Pending,
}

impl Kind {
    const ALL: [Kind; 10] = [
        Kind::Header,
        Kind::Intent,
        Kind::Result,
        Kind::Abort,
        Kind::Wake,
        Kind::Cancel,
        Kind::StepBegin,
        Kind::StepEnd,
        Kind::End,
        Kind::Pending,
    ];
}

/// One row of a journal, as [`Durable::rows`] gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Option<Kind>,
    /// Where it ends in the file.
    pub end: u64,
    /// The operation that it is of, by the row that began it.
    pub op: u64,
    /// The import that the operation calls; empty for a row of none.
    pub module: String,
    pub name: String,
    /// The request, the reply, the captures, the value, or the panic.
    pub bytes: Vec<u8>,
    pub probes: Option<Vec<u8>>,
    pub handles: Vec<u32>,
}

/// The rows of an instance: 0 and 0 for the main one's, or a step's op plus 1
/// and its attempt.
type Scope = (u64, u32);
const MAIN: Scope = (0, 0);

/// What the engine says of an import: its number there, and whether the host
/// does all its calls unasked.
#[derive(Clone, Copy)]
struct Site {
    number: u32,
    passes: bool,
}

/// The engine of one instance of a run's program: the main one, or a step's.
struct Instance {
    run: Arc<Mutex<Durable>>,
    scope: Scope,
    polls: u64,
    /// By the import's number at the host.
    sites: Vec<Option<Site>>,
    /// Of the main instance: a step's rows are never replayed.
    replaying: bool,
    diverged: Option<String>,
}

fn lock(run: &Mutex<Durable>) -> MutexGuard<'_, Durable> {
    run.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Instance {
    fn new(run: Arc<Mutex<Durable>>, scope: Scope) -> Instance {
        Instance {
            run,
            scope,
            polls: 0,
            sites: Vec::new(),
            replaying: false,
            diverged: None,
        }
    }

    fn put_scope(&self, w: &mut Writer) {
        w.u64(self.scope.0);
        w.u32(self.scope.1);
        w.u64(self.polls);
    }

    fn put_call(&self, w: &mut Writer, site: Site, part: Part) {
        self.put_scope(w);
        w.u32(site.number);
        let (kind, handle) = match part {
            Part::Call => (0, None),
            Part::Start => (1, None),
            Part::Finish { handle } => (2, Some(handle)),
            Part::Abort { handle } => (3, Some(handle)),
            Part::Wait => (4, None),
            Part::Release => (5, None),
        };
        w.u8(kind);
        if let Some(handle) = handle {
            w.u32(handle);
        }
    }

    /// cost: one job for each import that the program calls; else one lookup.
    fn site(&mut self, call: &Call<'_>) -> io::Result<Site> {
        if self.sites.len() <= call.import {
            self.sites.resize(call.import + 1, None);
        }
        if let Some(site) = self.sites[call.import] {
            return Ok(site);
        }
        let mut w = job(SITE);
        w.u8((self.scope != MAIN).into());
        w.str(call.module);
        w.str(call.name);
        let site = lock(&self.run).told(w, &mut NoHost, |r| Site {
            number: r.u32(),
            passes: flag(r),
        })?;
        self.sites[call.import] = Some(site);
        Ok(site)
    }

    /// A job whose answer says nothing.
    fn tell(&self, job: Writer) -> io::Result<()> {
        lock(&self.run).told(job, &mut NoHost, |_| ())
    }

    /// The resume diverged, as the engine says.
    fn stop(&mut self, why: String) -> String {
        self.replaying = false;
        self.diverged.get_or_insert(why).clone()
    }
}

impl Engine for Instance {
    fn before(&mut self, call: &Call<'_>, probe: &mut dyn Probe) -> io::Result<Before> {
        if call.part == Part::Release {
            return Ok(Before::Pass);
        }
        let site = self.site(call)?;
        if site.passes {
            return Ok(Before::Pass);
        }
        let mut run = lock(&self.run);
        let mut w = run.timed_job(BEFORE);
        self.put_call(&mut w, site, call.part);
        w.bytes.extend_from_slice(call.request);
        let (replaying, before) = run.told(w, probe, |r| {
            let replaying = flag(r);
            let before = match r.u8() {
                0 => Before::Pass,
                1 => Before::Dispatch(Ticket(r.u64())),
                2 => Before::Serve(r.rest().to_vec()),
                3 => Before::Refuse(text(r)),
                4 => Before::Resend(Ticket(r.u64()), r.rest().to_vec()),
                5 => Before::Diverged(text(r)),
                _ => Before::Panicked(panic(r)),
            };
            (replaying, before)
        })?;
        drop(run);
        self.replaying = replaying && self.scope == MAIN;
        if let Before::Diverged(why) = before {
            return Ok(Before::Diverged(self.stop(why)));
        }
        Ok(before)
    }

    fn after(&mut self, call: &Call<'_>, ticket: Ticket, reply: &[u8]) -> io::Result<()> {
        let site = self.site(call)?;
        let mut w = job(AFTER);
        self.put_call(&mut w, site, call.part);
        w.u64(ticket.0);
        w.bytes.extend_from_slice(reply);
        self.tell(w)
    }

    fn wake(&mut self, handles: &[u32]) -> io::Result<()> {
        let mut w = job(WAKE);
        self.put_scope(&mut w);
        for handle in handles {
            w.u32(*handle);
        }
        self.tell(w)
    }

    fn cancel(&mut self) -> io::Result<()> {
        let mut w = job(CANCELLED);
        self.put_scope(&mut w);
        self.tell(w)
    }

    fn poll(&mut self) {
        self.polls += 1;
    }

    /// A step's end is its caller's to write.
    fn end(&mut self, end: &End) -> io::Result<()> {
        if self.scope != MAIN {
            return Ok(());
        }
        let mut w = job(END);
        match end {
            End::Exit(status) => {
                w.u8(0);
                w.u8(*status);
            }
            End::Panic(panic) => {
                w.u8(1);
                put_panic(&mut w, panic);
            }
        }
        let early = lock(&self.run).told(w, &mut NoHost, |r| maybe(r, text))?;
        match early {
            Some(why) => Err(io::Error::other(self.stop(why))),
            None => Ok(()),
        }
    }

    fn resume(&mut self, probe: &mut dyn Probe) -> io::Result<Repairs> {
        if self.scope != MAIN {
            return Ok(Repairs::default());
        }
        let mut run = lock(&self.run);
        let w = run.timed_job(REPAIRS);
        let (replaying, repairs) = run.told(w, probe, |r| {
            let replaying = flag(r);
            let handle_end = r.u32();
            let repairs = (0..r.count())
                .map(|_| match r.u8() {
                    0 => Repair::Resend {
                        module: text(r),
                        name: text(r),
                        handle: r.u32(),
                        woken: flag(r),
                    },
                    _ => Repair::Settled {
                        handle: r.u32(),
                        woken: flag(r),
                    },
                })
                .collect();
            let repairs = Repairs {
                handle_end,
                repairs,
                lost: (0..r.count()).map(|_| (text(r), r.u64())).collect(),
            };
            (replaying, repairs)
        })?;
        drop(run);
        self.replaying = replaying;
        Ok(repairs)
    }

    fn replaying(&self) -> bool {
        self.replaying
    }

    fn waited(&mut self) -> Result<Waited, Diverged> {
        let mut w = job(WAITED);
        w.u64(self.polls);
        let told = lock(&self.run).told(w, &mut NoHost, |r| {
            let replaying = flag(r);
            let waited = match r.u8() {
                0 => {
                    let mut handles = Vec::new();
                    while r.ok() && !r.at_end() {
                        handles.push(r.u32());
                    }
                    Ok(Waited::Wake(handles))
                }
                1 => Ok(Waited::Cancel),
                _ => Err(text(r)),
            };
            (replaying, waited)
        });
        let (replaying, waited) = told.map_err(|e| Diverged(e.to_string()))?;
        self.replaying = replaying;
        waited.map_err(|why| Diverged(self.stop(why)))
    }

    fn ended_early(&mut self, how: &str) -> Option<Diverged> {
        if !self.replaying {
            return None;
        }
        let mut w = job(ENDED_EARLY);
        w.str(how);
        let told = lock(&self.run).told(w, &mut NoHost, |r| maybe(r, text));
        let why = told.unwrap_or_else(|e| Some(e.to_string()))?;
        Some(Diverged(self.stop(why)))
    }

    fn diverged(&self) -> Option<&str> {
        self.diverged.as_deref()
    }

    fn step(&mut self, ticket: Ticket) -> io::Result<Option<Step>> {
        if self.scope != MAIN {
            return Ok(None);
        }
        let mut w = job(STEP);
        w.u64(ticket.0);
        let step = lock(&self.run).told(w, &mut NoHost, |r| maybe(r, |r| (r.u32(), text(r))))?;
        Ok(step.map(|(attempt, key)| {
            let run = Arc::clone(&self.run);
            let instance = Instance::new(run, (ticket.0 + 1, attempt));
            Step {
                key,
                engine: Arc::new(Mutex::new(instance)),
            }
        }))
    }

    fn panicked(&mut self, _call: &Call<'_>, ticket: Ticket, panic: &Panic) -> io::Result<()> {
        if self.scope != MAIN {
            return Ok(());
        }
        let mut w = job(PANICKED);
        w.u64(ticket.0);
        put_panic(&mut w, panic);
        self.tell(w)
    }
}

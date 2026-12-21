//! The durable engine on the import boundary
//! (`docs/compiler/durable-runs.md`, "The Engine Is Orthogonal
//! To The Host"). A host gives every import call to its engine twice:
//! [`Engine::before`] with the import and its request, and
//! [`Engine::after`] with the reply, before the guest sees it. The engine
//! owns the journal. Hosts and providers know nothing of it, and a run
//! with no engine pays one check per call.
//!
//! The boundary's encoding, which the host builds and the engine stores
//! whole:
//! - a request is each scalar parameter in order, an integer as the uleb
//!   of its two's complement bits and a float as its 8 IEEE 754 bytes
//!   (little-endian, an `f32` widened bit for bit), then the bytes the
//!   call reads: the exchange buffer's argument bytes, whose length is
//!   not a parameter here, or the bytes of each reference argument of a
//!   C call;
//! - a reply is each scalar result in the same encoding, then the bytes
//!   the call wrote: its exchange buffer result, or the bytes each
//!   mutable reference argument of a C call holds after it.
//!
//! [`Tier1`] is tier 1's engine while a run goes forward: it records,
//! and refuses what a step must hold.
//!
//! Reference: Restate's SDKs sit between the handler and its context
//! calls in the same way. Each call is an entry with its full request,
//! and the runtime, not the service, decides what a retry resends.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use hd_base::{HashMap, leb};

use super::replay::{self, Diverged, Replay, Served};
use super::time::{self, Clocks, SystemClocks, Timeline};
use super::{
    Decision, End, Event, Journal, Op, Panic, Probe, Repair, Repairs, Scope, Sink, StepOutcome,
    Unsettled, Waited, Writer,
};

/// How a call uses its import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A call answered at once.
    Call,
    /// A `.start`: answered at once (status 0) or pending on a handle
    /// (status 1), which a later `.finish` or abort names.
    Start,
    /// The `.finish` of the pending call on `handle`.
    Finish { handle: u32 },
    /// The program abandons the pending call on `handle` (`hd:rt` `abort`).
    Abort { handle: u32 },
    /// The program waits for pending calls (`hd:rt` `block`); the reply's
    /// bytes are the ready handles, 4 little-endian bytes each.
    Wait,
    /// The program drops its last reference to a package handle object;
    /// no provider runs.
    Release,
}

/// One import call as the engine sees it.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    /// The import's number at its host: the same import always has the
    /// same number in one instance.
    pub import: usize,
    pub module: &'a str,
    pub name: &'a str,
    pub part: Part,
    /// The request, in the boundary's encoding.
    pub request: &'a [u8],
}

/// An engine's own number for a dispatched call, which [`Engine::after`]
/// gets back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(pub u64);

/// What a host does with a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Before {
    /// Dispatch it; the engine does not need its reply.
    Pass,
    /// Dispatch it, then give the reply to [`Engine::after`].
    Dispatch(Ticket),
    /// Do not dispatch it: deliver this reply, in the boundary's encoding.
    Serve(Vec<u8>),
    /// Do not dispatch it: end the run with `durable-unsupported` and this
    /// message.
    Refuse(String),
    /// Dispatch it as [`Before::Dispatch`] does, with this request in
    /// place of its own: a resume sends a call again with the time left
    /// of a sleep, or a call in flight from its intent.
    Resend(Ticket, Vec<u8>),
    /// Do not dispatch it: the resume diverged from its journal, as this
    /// message says. The run stops with no more rows: it stays as the
    /// journal has it.
    Diverged(String),
    /// Do not dispatch it: the step it finishes panicked, as its
    /// `StepEnd` row says, and the program panics with it at the call.
    Panicked(Panic),
}

/// A durable engine. Every method that writes returns only once its row
/// is durable, and an error stops the run.
pub trait Engine: Send {
    /// A call, before its dispatch. `probe` reaches the host's ordinary
    /// imports with the runtime's authority.
    ///
    /// # Errors
    /// The journal could not be written, or a probe failed.
    fn before(&mut self, call: &Call<'_>, probe: &mut dyn Probe) -> io::Result<Before>;

    /// The reply of a call [`Engine::before`] dispatched with `ticket`,
    /// before the guest sees it.
    ///
    /// # Errors
    /// The journal could not be written.
    fn after(&mut self, call: &Call<'_>, ticket: Ticket, reply: &[u8]) -> io::Result<()>;

    /// The host wakes the program with these ready handles.
    ///
    /// # Errors
    /// The journal could not be written.
    fn wake(&mut self, handles: &[u32]) -> io::Result<()>;

    /// The host cancels the program's entry.
    ///
    /// # Errors
    /// The journal could not be written.
    fn cancel(&mut self) -> io::Result<()>;

    /// The host polls the program.
    fn poll(&mut self);

    /// The run ended.
    ///
    /// # Errors
    /// The journal could not be written, or a resume ended before its
    /// journal did.
    fn end(&mut self, end: &End) -> io::Result<()>;

    /// Before the program starts: what the host repairs for a resume,
    /// or nothing for a run that starts fresh.
    ///
    /// # Errors
    /// The journal could not be written, or a probe failed.
    fn resume(&mut self, _probe: &mut dyn Probe) -> io::Result<Repairs> {
        Ok(Repairs::default())
    }

    /// Whether the engine replays its journal: the host discards the
    /// program's output, and its driver's waits are [`Engine::waited`]'s.
    fn replaying(&self) -> bool {
        false
    }

    /// The driver's wait while the engine replays: the wake or cancel
    /// the journal has there.
    ///
    /// # Errors
    /// The journal has something else there.
    fn waited(&mut self) -> Result<Waited, Diverged> {
        Err(Diverged("the engine replays nothing".into()))
    }

    /// The program ended as `how` says ("ended with status 0"): while the
    /// engine replays, the resume diverged there, and this is its
    /// message. The run then writes no more rows.
    fn ended_early(&mut self, _how: &str) -> Option<Diverged> {
        None
    }

    /// The divergence that stopped a resume, if one did: the embedder
    /// reports it as its refusal, since the run writes no report of it.
    fn diverged(&self) -> Option<&str> {
        None
    }

    /// The step that the call dispatched with `ticket` starts: the scope
    /// its instance's rows carry, and its key (`std.durable.step_key`).
    fn step(&self, _ticket: Ticket) -> Option<(Scope, String)> {
        None
    }

    /// The call dispatched with `ticket` raised the guest panic `panic`:
    /// a step's `.finish` records it as the step's end.
    ///
    /// # Errors
    /// The journal could not be written.
    fn panicked(&mut self, _call: &Call<'_>, _ticket: Ticket, _panic: &Panic) -> io::Result<()> {
        Ok(())
    }

    /// A row of a step's instance, under `scope`: `None` when the step is
    /// no longer running, so the row is not written.
    ///
    /// # Errors
    /// The journal could not be written.
    fn step_row(&mut self, _scope: Scope, _row: StepRow<'_>) -> io::Result<Option<Op>> {
        Ok(None)
    }
}

/// A row a step's instance writes ([`Engine::step_row`]).
#[derive(Clone, Copy, Debug)]
pub enum StepRow<'a> {
    Intent(&'a Call<'a>),
    Result(Op, &'a [u8]),
    Pending(Op, u32),
    Abort(Op),
    Wake(u64, &'a [u32]),
    Cancel(u64),
}

/// A step's request to its host: the exchange bytes, a uleb length and
/// that many bytes, which hold the step's name (a uleb length, then
/// UTF-8) and then the frame of its captures (`std.remote.step_run`).
fn step_request(request: &[u8]) -> Option<(&str, &[u8])> {
    let mut at = 0;
    let n = usize::try_from(leb::get(request, &mut at, 64)?).ok()?;
    let body = request.get(at..at.checked_add(n)?)?;
    let mut at = 0;
    let len = usize::try_from(leb::get(body, &mut at, 64)?).ok()?;
    let end = at.checked_add(len)?;
    let name = std::str::from_utf8(body.get(at..end)?).ok()?;
    Some((name, &body[end..]))
}

/// The request [`step_request`] reads.
fn step_request_of(name: &str, captures: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(name.len() + captures.len() + 10);
    leb::put(&mut body, name.len() as u64);
    body.extend_from_slice(name.as_bytes());
    body.extend_from_slice(captures);
    let mut request = Vec::with_capacity(body.len() + 5);
    leb::put(&mut request, body.len() as u64);
    request.extend(body);
    request
}

fn is_step_start(call: &Call<'_>) -> bool {
    call.part == Part::Start && call.module == "hd:rt" && call.name == "step.start"
}

/// A step of the run: its name, the count of earlier steps of that name
/// in the run, its latest attempt and its captures' frame.
#[derive(Debug)]
struct StepRun {
    name: String,
    count: u32,
    attempt: u32,
    captures: Vec<u8>,
}

/// Tier 1's engine while a run goes forward. Each call that is an
/// operation gets an `Intent`, with the probes its file check needs,
/// before it is dispatched and a `Result` before the guest sees its
/// reply. A pending `.start` gets a `Pending` row with its handle before
/// the guest sees it, and its result is its `.finish`'s reply; an abort
/// is recorded before the provider hears it. What a step must hold is refused, since no step exists yet.
///
/// Cost: per call, one table lookup by name, the row's encode and write,
/// and one sync; per pending call, one map entry until it ends.
#[derive(Debug)]
pub struct Tier1<S: Sink> {
    journal: Writer<S>,
    /// The op of each pending call, by its handle.
    pending: HashMap<u32, Op>,
    polls: u64,
    /// The rows a resume serves, until its boundary.
    replay: Option<Replay>,
    /// A resume's calls in flight, in row order.
    in_flight: Vec<Flight>,
    /// The resends the host makes next, in order: op, handle and
    /// request.
    resends: VecDeque<(Op, u32, Vec<u8>)>,
    /// The resend being dispatched.
    resending: Option<(Op, u32)>,
    /// The `.finish` reply of each settled call in flight, by handle.
    held: HashMap<u32, Vec<u8>>,
    /// The driver's wake or cancel came from the journal: no row.
    served: bool,
    /// The host handles the journal's completed calls made, which the
    /// resume loses ([`Repairs::lost`]).
    lost: Vec<(&'static str, u64)>,
    diverged: Option<String>,
    /// The clocks durable time reads (`time.rs`).
    clocks: Box<dyn Clocks>,
    /// The run's steps, by op.
    steps: HashMap<Op, StepRun>,
    /// The count of steps of each name so far.
    names: HashMap<String, u32>,
    /// The run's monotonic timeline in this process.
    timeline: Timeline,
}

/// What tier 1 does with an import, by its module and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Not an operation: output, `hd:prim`, and what the run pins.
    Skip,
    Record,
    /// Starts a runtime structure, which only a step may do.
    Refuse(&'static str),
    /// A step: its `StepBegin` is its intent, and its `StepEnd` its
    /// result.
    Step,
}

fn class(module: &str, name: &str) -> Class {
    match module {
        // Pure, or the run's own arguments, pinned in `run.json`.
        "hd:prim" | "hd:Args" => Class::Skip,
        "hd:rt" => match name {
            "thread_spawn" => Class::Refuse("start a thread"),
            "stdout"
            | "stderr"
            | "panic"
            | "fact"
            | "thread_watch.start"
            | "thread_watch.finish"
            // A fact of the run: a durable run's host runs steps in step
            // instances.
            | "step_mode" => Class::Skip,
            "step.start" | "step.finish" => Class::Step,
            _ => Class::Record,
        },
        // Console output; whether it is a terminal is a fact of the run.
        // A `Write` handle's write can wait, so it is an operation, whose
        // handle a wake names.
        "hd:Console" => match name {
            "is_terminal" | "terminal_size" => Class::Record,
            _ if name.starts_with("Write.") => Class::Record,
            _ => Class::Skip,
        },
        "hd:Workers" | "hd:WorkerPort" => Class::Refuse("use a worker"),
        "hd:HttpServer" if name == "start" || name.starts_with("start.") => {
            Class::Refuse("listen as a server")
        }
        _ => Class::Record,
    }
}

impl<S: Sink> Tier1<S> {
    /// The engine of a run whose journal is `journal`.
    #[must_use]
    pub fn new(journal: Writer<S>) -> Tier1<S> {
        Tier1::timed(journal, Box::new(SystemClocks::default()))
    }

    /// The engine of a run whose journal is `journal`, which reads
    /// `clocks`: its monotonic time starts at 0.
    #[must_use]
    pub fn timed(journal: Writer<S>, clocks: Box<dyn Clocks>) -> Tier1<S> {
        let timeline = Timeline::start(&*clocks, Duration::ZERO, None);
        Tier1 {
            journal,
            pending: HashMap::default(),
            polls: 0,
            replay: None,
            in_flight: Vec::new(),
            resends: VecDeque::new(),
            resending: None,
            held: HashMap::default(),
            served: false,
            lost: Vec::new(),
            diverged: None,
            clocks,
            timeline,
            steps: HashMap::default(),
            names: HashMap::default(),
        }
    }

    /// Notes the step `op`, attempt 0, named `name` with `captures`.
    fn begun(&mut self, op: Op, name: &str, captures: &[u8]) {
        let count = self.names.entry(name.to_owned()).or_default();
        self.steps.insert(
            op,
            StepRun {
                name: name.to_owned(),
                count: *count,
                attempt: 0,
                captures: captures.to_vec(),
            },
        );
        *count += 1;
    }

    /// The next attempt of the unfinished step `op`, whose `StepBegin` is
    /// durable when this returns.
    fn retry(&mut self, op: Op) -> io::Result<()> {
        let run = self
            .steps
            .get_mut(&op)
            .ok_or_else(|| io::Error::other(format!("op {} is no step of the run", op.0)))?;
        run.attempt += 1;
        self.journal.step_retry(op, run.attempt, &run.captures)
    }

    /// The engine of a resume of `journal`, which `writer` continues
    /// ([`Writer::resume`]): it replays every row, then goes on live.
    /// `origin` is the run's start on the wall clock, which its
    /// monotonic time continues from.
    ///
    /// # Errors
    /// The journal holds what this engine cannot resume: a call with no
    /// reply that rows follow.
    pub fn resume(
        journal: &Journal,
        writer: Writer<S>,
        origin: SystemTime,
    ) -> io::Result<Tier1<S>> {
        Tier1::resume_timed(journal, writer, origin, Box::new(SystemClocks::default()))
    }

    /// [`Tier1::resume`], reading `clocks`. The run's monotonic time
    /// goes on from `max(last recorded reading, wall now - origin)`,
    /// computed once, here.
    ///
    /// # Errors
    /// As [`Tier1::resume`].
    pub fn resume_timed(
        journal: &Journal,
        writer: Writer<S>,
        origin: SystemTime,
        clocks: Box<dyn Clocks>,
    ) -> io::Result<Tier1<S>> {
        let flying = replay::in_flight(journal).map_err(io::Error::other)?;
        let timeline = Timeline::start(&*clocks, time::last_reading(journal), Some(origin));
        let mut engine = Tier1::timed(writer, clocks);
        engine.timeline = timeline;
        // The run's steps, in row order, so each count is as the run
        // made it.
        for (i, event) in journal.events().iter().enumerate() {
            match event {
                Event::StepBegin {
                    attempt: 0,
                    name: Some(name),
                    captures,
                    ..
                } => engine.begun(Op(i as u64), name, captures),
                Event::StepBegin { step, attempt, .. } => {
                    if let Some(run) = engine.steps.get_mut(step) {
                        run.attempt = *attempt;
                    }
                }
                _ => {}
            }
        }
        let flight = |f: replay::Flying| match journal.event(f.op) {
            Some(Event::Intent {
                import,
                request,
                probes,
                ..
            }) => {
                let (module, name) = journal.import(*import).unwrap_or_default();
                Flight {
                    op: f.op,
                    module: module.to_owned(),
                    name: name.to_owned(),
                    request: request.clone(),
                    probes: probes.clone(),
                    handle: f.handle,
                    woken: f.woken,
                    step: false,
                }
            }
            Some(Event::StepBegin {
                name: Some(name),
                captures,
                ..
            }) => Flight {
                op: f.op,
                module: "hd:rt".into(),
                name: "step.start".into(),
                request: step_request_of(name, captures),
                probes: None,
                handle: f.handle,
                woken: f.woken,
                step: true,
            },
            _ => unreachable!("ruled out: an unfinished op is an intent or a step"),
        };
        engine.in_flight = flying.into_iter().map(flight).collect();
        engine.lost = replay::made(journal);
        let replay = Replay::new(journal);
        engine.replay = (!replay.done()).then_some(replay);
        Ok(engine)
    }

    /// The journal.
    #[must_use]
    pub fn journal(&self) -> &Writer<S> {
        &self.journal
    }

    fn diverge(&mut self, Diverged(message): Diverged) -> Before {
        self.replay = None;
        self.diverged.get_or_insert(message.clone());
        Before::Diverged(message)
    }

    /// Ends the replay once its last row is served.
    fn served(&mut self, before: Before) -> Before {
        if self.replay.as_ref().is_some_and(Replay::done) {
            self.replay = None;
        }
        before
    }

    /// A call while the engine replays.
    fn replayed(&mut self, call: &Call<'_>, probe: &mut dyn Probe) -> io::Result<Before> {
        let Some(cursor) = self.replay.as_mut() else {
            unreachable!("ruled out: called while replaying")
        };
        let served = match call.part {
            Part::Release => return Ok(Before::Pass),
            Part::Start if is_step_start(call) => {
                let Some((name, captures)) = step_request(call.request) else {
                    return Err(io::Error::other("a step's request does not decode"));
                };
                match cursor.step(name, captures) {
                    Ok(Served::Pending(op, handle)) => {
                        self.pending.insert(handle, op);
                        Before::Serve(replay::pending_reply(handle))
                    }
                    // Its `.start` has no answer: the program starts the
                    // step again here, as a new attempt.
                    Ok(Served::Unfinished(op)) => {
                        self.replay = None;
                        self.retry(op)?;
                        return Ok(Before::Dispatch(Ticket(op.0)));
                    }
                    Ok(Served::Reply(_)) => unreachable!("ruled out: a step's start has no reply"),
                    Err(d) => return Ok(self.diverge(d)),
                }
            }
            Part::Call | Part::Start => match cursor.call(call.module, call.name, call.request) {
                Ok(Served::Reply(reply)) => Before::Serve(reply),
                Ok(Served::Pending(op, handle)) => {
                    self.pending.insert(handle, op);
                    Before::Serve(replay::pending_reply(handle))
                }
                Ok(Served::Unfinished(op)) => {
                    self.replay = None;
                    return self.boundary_call(call, op, probe);
                }
                Err(d) => return Ok(self.diverge(d)),
            },
            Part::Finish { handle } | Part::Abort { handle } => {
                let finish = matches!(call.part, Part::Finish { .. });
                let Some(&op) = self.pending.get(&handle) else {
                    let what = if finish { "finished" } else { "aborted" };
                    let d = cursor.unexpected(&format!(
                        "{what} handle {handle}, which no call it made holds"
                    ));
                    return Ok(self.diverge(d));
                };
                let served = if finish {
                    cursor.finish(op, handle).map(|served| match served {
                        Ok(reply) => Before::Serve(reply),
                        Err(panic) => Before::Panicked(panic),
                    })
                } else {
                    cursor.abort(op, handle).map(|()| Before::Serve(Vec::new()))
                };
                match served {
                    Ok(before) => {
                        self.pending.remove(&handle);
                        before
                    }
                    Err(d) => return Ok(self.diverge(d)),
                }
            }
            Part::Wait => match cursor.wait(self.polls, false) {
                Ok(Waited::Wake(handles)) => Before::Serve(replay::batch(&handles)),
                Ok(Waited::Cancel) => unreachable!("ruled out: a block takes no cancel"),
                Err(d) => return Ok(self.diverge(d)),
            },
        };
        Ok(self.served(served))
    }

    /// The call `call` whose intent, `op`, is the journal's last row: it
    /// was dispatched and has no reply. Tier 1's `decide` settles it now,
    /// at the boundary, as the program makes it again.
    fn boundary_call(
        &mut self,
        call: &Call<'_>,
        op: Op,
        probe: &mut dyn Probe,
    ) -> io::Result<Before> {
        // A reading has no effect to check: the run's time answers it.
        if time::is_monotonic(call.module, call.name) {
            let reply = time::reply(self.timeline.reading(&*self.clocks));
            self.journal.result(op, &reply)?;
            return Ok(Before::Serve(reply));
        }
        let probes = self
            .in_flight
            .iter()
            .find(|f| f.op == op)
            .and_then(|f| f.probes.clone());
        let unsettled = Unsettled {
            module: call.module,
            name: call.name,
            request: call.request,
            probes: probes.as_deref(),
        };
        Ok(match super::decide(&unsettled, probe)? {
            // The program never held what a lost call made, so it is
            // made again; a sleep for the time it has left.
            Decision::Resend | Decision::Lost => {
                match super::sleep_remaining(&unsettled, self.clocks.wall()) {
                    Some(left) => Before::Resend(Ticket(op.0), nanos(left)),
                    None => Before::Dispatch(Ticket(op.0)),
                }
            }
            Decision::Deliver(reply) | Decision::Fail(reply) => {
                self.journal.result(op, &reply)?;
                Before::Serve(reply)
            }
        })
    }
}

/// A call in flight at a resume: its intent, and the handle its `.start`
/// is pending on, with whether a wake named it.
#[derive(Debug)]
struct Flight {
    op: Op,
    module: String,
    name: String,
    request: Vec<u8>,
    probes: Option<Vec<u8>>,
    handle: Option<u32>,
    woken: bool,
    /// A step's `.start`, which a resume starts again as a new attempt.
    step: bool,
}

/// A sleep's request for `left` nanoseconds.
fn nanos(left: i64) -> Vec<u8> {
    let mut request = Vec::new();
    crate::journal::put_int_arg(&mut request, left);
    request
}

/// A ready `.start`'s reply as its `.finish` gives it: without the
/// status 0 before it.
fn finish_reply(start: &[u8]) -> io::Result<Vec<u8>> {
    let mut at = 0;
    match leb::get(start, &mut at, 64) {
        Some(0) => Ok(start[at..].to_vec()),
        _ => Err(io::Error::other("a ready reply has no status 0")),
    }
}

/// A `.start`'s reply that is pending: its handle.
fn pending_handle(reply: &[u8]) -> Option<u32> {
    let mut at = 0;
    let status = leb::get(reply, &mut at, 64)?;
    let handle = leb::get(reply, &mut at, 64)?;
    (status == 1).then(|| u32::try_from(handle).ok()).flatten()
}

/// A wait's ready handles: the reply's bytes after its count.
fn ready_handles(reply: &[u8]) -> Option<Vec<u32>> {
    let mut at = 0;
    leb::get(reply, &mut at, 64)?;
    let (handles, rest) = reply.get(at..)?.as_chunks::<4>();
    rest.is_empty()
        .then(|| handles.iter().map(|h| u32::from_le_bytes(*h)).collect())
}

/// The ticket of a wait, which has no op.
const WAIT: Ticket = Ticket(u64::MAX);

impl<S: Sink + Send> Engine for Tier1<S> {
    fn before(&mut self, call: &Call<'_>, probe: &mut dyn Probe) -> io::Result<Before> {
        match class(call.module, call.name) {
            Class::Skip => return Ok(Before::Pass),
            Class::Refuse(what) => {
                return Ok(Before::Refuse(format!(
                    "a durable run cannot {what} outside a step (`{}` `{}`)",
                    call.module, call.name
                )));
            }
            Class::Record | Class::Step => {}
        }
        // A resend the host makes before the program starts again: the
        // `.start` goes out under its op, with no new intent.
        if call.part == Part::Start
            && let Some((op, handle, request)) = self.resends.pop_front()
        {
            self.resending = Some((op, handle));
            return Ok(Before::Resend(Ticket(op.0), request));
        }
        if self.replay.is_some() {
            return self.replayed(call, probe);
        }
        Ok(match call.part {
            Part::Release => Before::Pass,
            Part::Wait => Before::Dispatch(WAIT),
            Part::Abort { handle } => {
                self.held.remove(&handle);
                if let Some(op) = self.pending.remove(&handle) {
                    self.journal.abort(op)?;
                }
                Before::Pass
            }
            // A `.finish` of a call that was never an operation passes.
            Part::Finish { handle } => match self.pending.remove(&handle) {
                // A call in flight at the resume, settled there: its
                // result goes in the journal where the program takes it.
                Some(op) if let Some(reply) = self.held.remove(&handle) => {
                    self.journal.result(op, &reply)?;
                    Before::Serve(reply)
                }
                Some(op) => Before::Dispatch(Ticket(op.0)),
                None => Before::Pass,
            },
            Part::Start if is_step_start(call) => {
                let Some((name, captures)) = step_request(call.request) else {
                    return Err(io::Error::other("a step's request does not decode"));
                };
                let op = self.journal.step_begin(name, captures)?;
                self.begun(op, name, captures);
                Before::Dispatch(Ticket(op.0))
            }
            // The run's time, not the process's (`time.rs`).
            Part::Call if time::is_monotonic(call.module, call.name) => {
                let reply = time::reply(self.timeline.reading(&*self.clocks));
                let op = self.journal.intent(
                    call.import,
                    (call.module, call.name),
                    Scope::Main,
                    call.request,
                    None,
                )?;
                self.journal.result(op, &reply)?;
                Before::Serve(reply)
            }
            Part::Call | Part::Start => {
                // What the file check will need, before the call can
                // change it (`decide.rs`).
                let wall = self.clocks.wall();
                let probes = super::probes(call.module, call.name, call.request, wall, probe)?;
                let op = self.journal.intent(
                    call.import,
                    (call.module, call.name),
                    Scope::Main,
                    call.request,
                    probes.as_deref(),
                )?;
                Before::Dispatch(Ticket(op.0))
            }
        })
    }

    fn after(&mut self, call: &Call<'_>, ticket: Ticket, reply: &[u8]) -> io::Result<()> {
        if let Some((op, handle)) = self.resending.take() {
            // The resend adopted the handle the program holds, whose
            // `Pending` row the journal has; or it finished at once, and
            // its reply waits for the program's `.finish`.
            debug_assert_eq!(ticket.0, op.0);
            return match pending_handle(reply) {
                Some(h) if h == handle => Ok(()),
                Some(h) => Err(io::Error::other(format!(
                    "the resend of op {} took handle {h}, not its own {handle}",
                    op.0
                ))),
                None => {
                    self.held.insert(handle, finish_reply(reply)?);
                    Ok(())
                }
            };
        }
        if call.part == Part::Wait {
            let handles = ready_handles(reply)
                .ok_or_else(|| io::Error::other("a wait's reply is not a handle batch"))?;
            return self.journal.wake(Scope::Main, self.polls, &handles);
        }
        let op = Op(ticket.0);
        if call.part == Part::Start
            && let Some(handle) = pending_handle(reply)
        {
            // Durable before the guest holds the handle, so a resume
            // knows which call every handle it holds names.
            self.journal.pending(op, handle)?;
            self.pending.insert(handle, op);
            return Ok(());
        }
        if let Some(run) = self.steps.get(&op) {
            if call.part == Part::Start {
                return Err(io::Error::other("a step's start was answered at once"));
            }
            let outcome = StepOutcome::Returned(reply.to_vec());
            return self.journal.step_end(op, run.attempt, &outcome);
        }
        self.journal.result(op, reply)
    }

    fn wake(&mut self, handles: &[u32]) -> io::Result<()> {
        if std::mem::take(&mut self.served) {
            return Ok(());
        }
        self.journal.wake(Scope::Main, self.polls, handles)
    }

    fn cancel(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.served) {
            return Ok(());
        }
        self.journal.cancel(Scope::Main, self.polls)
    }

    fn poll(&mut self) {
        self.polls += 1;
    }

    fn end(&mut self, end: &End) -> io::Result<()> {
        let ended = match end {
            End::Exit(status) => format!("ended with status {status}"),
            End::Panic(p) => format!("panicked with {}", p.category),
        };
        if let Some(Diverged(message)) = self.ended_early(&ended) {
            return Err(io::Error::other(message));
        }
        if self.diverged.is_some() {
            return Ok(());
        }
        self.journal.end(end)
    }

    fn diverged(&self) -> Option<&str> {
        self.diverged.as_deref()
    }

    fn ended_early(&mut self, how: &str) -> Option<Diverged> {
        let d = self.replay.as_ref()?.unexpected(how);
        let Before::Diverged(message) = self.diverge(d) else {
            unreachable!("ruled out: a divergence")
        };
        Some(Diverged(message))
    }

    fn resume(&mut self, probe: &mut dyn Probe) -> io::Result<Repairs> {
        let mut repairs = Repairs {
            handle_end: self.journal.handle_end(),
            repairs: Vec::new(),
            lost: std::mem::take(&mut self.lost),
        };
        let mut retried = Vec::new();
        for flight in &self.in_flight {
            let Some(handle) = flight.handle else {
                continue;
            };
            // An unfinished step starts again from its start, as a new
            // attempt under the same op and handle.
            if flight.step {
                retried.push(flight.op);
                self.resends
                    .push_back((flight.op, handle, flight.request.clone()));
                repairs.repairs.push(Repair::Resend {
                    module: flight.module.clone(),
                    name: flight.name.clone(),
                    handle,
                    woken: flight.woken,
                });
                continue;
            }
            let unsettled = Unsettled {
                module: &flight.module,
                name: &flight.name,
                request: &flight.request,
                probes: flight.probes.as_deref(),
            };
            let woken = flight.woken;
            let settled = |reply| (handle, reply);
            let held = match super::decide(&unsettled, probe)? {
                Decision::Deliver(reply) | Decision::Fail(reply) => {
                    Some(settled(finish_reply(&reply)?))
                }
                Decision::Lost => super::lost_reply(&flight.module, &flight.name).map(settled),
                Decision::Resend => None,
            };
            if let Some((handle, reply)) = held {
                self.held.insert(handle, reply);
                repairs.repairs.push(Repair::Settled { handle, woken });
                continue;
            }
            // A sleep is set for what remains of its deadline.
            let request = super::sleep_remaining(&unsettled, self.clocks.wall())
                .map_or_else(|| flight.request.clone(), nanos);
            self.resends.push_back((flight.op, handle, request));
            repairs.repairs.push(Repair::Resend {
                module: flight.module.clone(),
                name: flight.name.clone(),
                handle,
                woken,
            });
        }
        for op in retried {
            self.retry(op)?;
        }
        Ok(repairs)
    }

    fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    fn step(&self, ticket: Ticket) -> Option<(Scope, String)> {
        let op = Op(ticket.0);
        let run = self.steps.get(&op)?;
        let scope = Scope::Step {
            step: op,
            attempt: run.attempt,
        };
        let run_id = crate::runs::id_text(self.journal.run());
        Some((scope, format!("{run_id}/{}/{}", run.name, run.count)))
    }

    fn panicked(&mut self, call: &Call<'_>, ticket: Ticket, panic: &Panic) -> io::Result<()> {
        let op = Op(ticket.0);
        // A step past the time limit has no end: a resume may give it
        // more time (`cli.durable.step.stopped`).
        match self.steps.get(&op) {
            Some(run)
                if matches!(call.part, Part::Finish { .. })
                    && panic.category != hd_host_abi::messages::TIME_LIMIT_CATEGORY =>
            {
                let outcome = StepOutcome::Panic(panic.clone());
                self.journal.step_end(op, run.attempt, &outcome)
            }
            _ => Ok(()),
        }
    }

    fn step_row(&mut self, scope: Scope, row: StepRow<'_>) -> io::Result<Option<Op>> {
        if !self.journal.running(scope) {
            return Ok(None);
        }
        match row {
            StepRow::Intent(call) => {
                let (module, name) = (call.module, call.name);
                return (self.journal)
                    .intent(call.import, (module, name), scope, call.request, None)
                    .map(Some);
            }
            StepRow::Result(op, reply) => self.journal.result(op, reply)?,
            StepRow::Pending(op, handle) => self.journal.pending(op, handle)?,
            StepRow::Abort(op) => self.journal.abort(op)?,
            StepRow::Wake(poll, handles) => self.journal.wake(scope, poll, handles)?,
            StepRow::Cancel(poll) => self.journal.cancel(scope, poll)?,
        }
        Ok(None)
    }

    fn waited(&mut self) -> Result<Waited, Diverged> {
        let Some(replay) = self.replay.as_mut() else {
            return Err(Diverged("the resume replays nothing".into()));
        };
        match replay.wait(self.polls, true) {
            Ok(waited) => {
                self.served = true;
                if replay.done() {
                    self.replay = None;
                }
                Ok(waited)
            }
            Err(d) => {
                let Before::Diverged(message) = self.diverge(d) else {
                    unreachable!("ruled out: a divergence")
                };
                Err(Diverged(message))
            }
        }
    }
}

/// The engine of a step's instance in a durable run: it writes that
/// instance's rows into the run's journal under the step attempt's
/// scope, through the main engine, and never serves one. A resume
/// starts an unfinished step again from its start, so none is replayed
/// (`cli.durable.step.calls`). What starts a runtime structure, which
/// a step may hold, is not an operation here, and neither is the
/// instance's own port, which carries its frame and reply.
///
/// Cost: per call, the main engine's lock and the row's write; per
/// pending call, one map entry until it ends.
pub struct InStep {
    main: Arc<Mutex<dyn Engine>>,
    scope: Scope,
    pending: HashMap<u32, Op>,
    polls: u64,
}

impl InStep {
    /// The engine of the instance that runs `scope`'s step attempt.
    #[must_use]
    pub fn new(main: Arc<Mutex<dyn Engine>>, scope: Scope) -> InStep {
        InStep {
            main,
            scope,
            pending: HashMap::default(),
            polls: 0,
        }
    }

    fn row(&self, row: StepRow<'_>) -> io::Result<Option<Op>> {
        self.main
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .step_row(self.scope, row)
    }
}

impl Engine for InStep {
    fn before(&mut self, call: &Call<'_>, _probe: &mut dyn Probe) -> io::Result<Before> {
        match class(call.module, call.name) {
            Class::Skip | Class::Refuse(_) | Class::Step => return Ok(Before::Pass),
            Class::Record if call.module == "hd:WorkerPort" => return Ok(Before::Pass),
            Class::Record => {}
        }
        Ok(match call.part {
            Part::Release => Before::Pass,
            Part::Wait => Before::Dispatch(WAIT),
            Part::Abort { handle } => {
                if let Some(op) = self.pending.remove(&handle) {
                    self.row(StepRow::Abort(op))?;
                }
                Before::Pass
            }
            Part::Finish { handle } => match self.pending.remove(&handle) {
                Some(op) => Before::Dispatch(Ticket(op.0)),
                None => Before::Pass,
            },
            Part::Call | Part::Start => match self.row(StepRow::Intent(call))? {
                Some(op) => Before::Dispatch(Ticket(op.0)),
                None => Before::Pass,
            },
        })
    }

    fn after(&mut self, call: &Call<'_>, ticket: Ticket, reply: &[u8]) -> io::Result<()> {
        if call.part == Part::Wait {
            let handles = ready_handles(reply)
                .ok_or_else(|| io::Error::other("a wait's reply is not a handle batch"))?;
            return self.row(StepRow::Wake(self.polls, &handles)).map(drop);
        }
        let op = Op(ticket.0);
        if call.part == Part::Start
            && let Some(handle) = pending_handle(reply)
        {
            self.row(StepRow::Pending(op, handle))?;
            self.pending.insert(handle, op);
            return Ok(());
        }
        self.row(StepRow::Result(op, reply)).map(drop)
    }

    fn wake(&mut self, handles: &[u32]) -> io::Result<()> {
        self.row(StepRow::Wake(self.polls, handles)).map(drop)
    }

    fn cancel(&mut self) -> io::Result<()> {
        self.row(StepRow::Cancel(self.polls)).map(drop)
    }

    fn poll(&mut self) {
        self.polls += 1;
    }

    /// The step's end is its caller's to write.
    fn end(&mut self, _end: &End) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

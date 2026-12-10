//! The durable engine on the import boundary
//! (`docs/future-work/DURABLE_EXECUTION.md`, "The engine is orthogonal
//! to the host"). A host gives every import call to its engine twice:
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
use std::time::{Duration, SystemTime};

use hd_base::{HashMap, leb};

use super::replay::{self, Diverged, Replay, Served};
use super::time::{self, Clocks, SystemClocks, Timeline};
use super::{
    Decision, End, Event, Journal, Op, Probe, Repair, Repairs, Scope, Sink, Unsettled, Waited,
    Writer,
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
            | "step_isolated" => Class::Skip,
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
        }
    }

    /// The engine of a resume of `journal`, which `writer` continues
    /// ([`Writer::resume`]): it replays every row, then goes on live.
    /// `origin` is the run's start on the wall clock, which its
    /// monotonic time continues from.
    ///
    /// # Errors
    /// The journal holds what this engine cannot resume: a step, or a
    /// call with no reply that rows follow.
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
        let (pending, inline) = replay::in_flight(journal).map_err(io::Error::other)?;
        let flight = |op: Op, handle: Option<u32>, woken: bool| {
            let Some(Event::Intent {
                import,
                request,
                probes,
                ..
            }) = journal.event(op)
            else {
                unreachable!("ruled out: an unfinished op is an intent")
            };
            let (module, name) = journal.import(*import).unwrap_or_default();
            Flight {
                op,
                module: module.to_owned(),
                name: name.to_owned(),
                request: request.clone(),
                probes: probes.clone(),
                handle,
                woken,
            }
        };
        let timeline = Timeline::start(&*clocks, time::last_reading(journal), Some(origin));
        let mut engine = Tier1::timed(writer, clocks);
        engine.timeline = timeline;
        engine.in_flight = pending
            .into_iter()
            .map(|(op, h, woken)| flight(op, Some(h), woken))
            .chain(inline.map(|op| flight(op, None, false)))
            .collect();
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

    /// The divergence that stopped a resume, if one did.
    #[must_use]
    pub fn diverged(&self) -> Option<&str> {
        self.diverged.as_deref()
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
                    cursor.finish(op, handle).map(Before::Serve)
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
            Class::Record => {}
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
        for flight in &self.in_flight {
            let Some(handle) = flight.handle else {
                continue;
            };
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
        Ok(repairs)
    }

    fn replaying(&self) -> bool {
        self.replay.is_some()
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

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

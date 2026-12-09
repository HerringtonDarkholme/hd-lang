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

use std::io;

use hd_base::{HashMap, leb};

use super::{End, Op, Probe, Scope, Sink, Writer};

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
    /// The journal could not be written.
    fn end(&mut self, end: &End) -> io::Result<()>;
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
            | "thread_watch.finish" => Class::Skip,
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
        Tier1 {
            journal,
            pending: HashMap::default(),
            polls: 0,
        }
    }

    /// The journal.
    #[must_use]
    pub fn journal(&self) -> &Writer<S> {
        &self.journal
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
        Ok(match call.part {
            Part::Release => Before::Pass,
            Part::Wait => Before::Dispatch(WAIT),
            Part::Abort { handle } => {
                if let Some(op) = self.pending.remove(&handle) {
                    self.journal.abort(op)?;
                }
                Before::Pass
            }
            // A `.finish` of a call that was never an operation passes.
            Part::Finish { handle } => match self.pending.remove(&handle) {
                Some(op) => Before::Dispatch(Ticket(op.0)),
                None => Before::Pass,
            },
            Part::Call | Part::Start => {
                // What the file check will need, before the call can
                // change it (`decide.rs`).
                let probes = super::probes(call.module, call.name, call.request, probe)?;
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
        self.journal.wake(Scope::Main, self.polls, handles)
    }

    fn cancel(&mut self) -> io::Result<()> {
        self.journal.cancel(Scope::Main, self.polls)
    }

    fn poll(&mut self) {
        self.polls += 1;
    }

    fn end(&mut self, end: &End) -> io::Result<()> {
        self.journal.end(end)
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

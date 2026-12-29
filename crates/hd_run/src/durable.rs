//! A durable run on the import boundary (`docs/compiler/durable-runs.md`,
//! "The Engine Is Orthogonal To The Host"). A host gives every import call to
//! its engine twice: [`Engine::before`] with the import and its request, and
//! [`Engine::after`] with the reply, before the guest sees it. The engine
//! owns the journal. Hosts and providers know nothing of it, and a run with
//! no engine pays one check per call.
//!
//! The engine is an hd program, `selfhost/src/durable`, which
//! `hd_stages::durable` runs: what a journal holds, what a run records, what
//! a resume replays, sends again or refuses, and what the directory of a run
//! is are all its decisions. Here is only what a host and it say to each
//! other, and the file system calls it asks for ([`files`]).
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
//! Reference: Restate's SDKs sit between the handler and its context
//! calls in the same way. Each call is an entry with its full request,
//! and the runtime, not the service, decides what a retry resends.

use std::io;
use std::sync::{Arc, Mutex};

pub mod files;

/// The name of the runtime's own probe for `create_temp_dir!` ("The File
/// Check"), in `hd:FsWrite`: not a method of the trait. Its arguments are
/// the prefix, then the recorded name (`Path?`). It answers the name the
/// call will make: a fresh one, or the recorded one.
pub const TEMP_NAME: &str = "create_temp_dir.name";

/// The name of the runtime's own probe for an append's check, in
/// `hd:FsRead`: not a method of the trait. Its arguments are a `Path`, where
/// to start (`u64`), and the most bytes to read (`u64`). It answers those
/// bytes (`List[u8]?`), or none for a file that cannot be read.
pub const READ_PART: &str = "read_bytes.part";

/// A panic, as the host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panic {
    pub category: String,
    pub message: String,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Exit(u8),
    Panic(Panic),
}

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

/// A program's request where the journal has another: the stop of a
/// resume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diverged(pub String);

/// The driver's wait while the engine replays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waited {
    /// It ended with these ready handles.
    Wake(Vec<u32>),
    /// The host cancelled the program's entry there.
    Cancel,
}

/// What a host does for a resume before the program starts again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repairs {
    /// The host issues its next handles from here: every handle the
    /// program holds is below.
    pub handle_end: u32,
    pub repairs: Vec<Repair>,
    /// The resources that the journal's completed calls made, by the name
    /// of their type in the host ABI and their handle: nothing is behind
    /// them in this process, so the host closes each before any resend.
    pub lost: Vec<(String, u64)>,
}

/// What a host does for one call that was in flight. `woken` says that the
/// journal has the handle's wake already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repair {
    /// Calls the `.start` import again, and gives its pending call the
    /// handle that the program holds.
    Resend {
        module: String,
        name: String,
        handle: u32,
        woken: bool,
    },
    /// The call on `handle` is over: its `.finish` has an answer.
    Settled { handle: u32, woken: bool },
}

/// A step that a call starts: its key (`std.durable.step_key`), and the
/// engine of the instance that runs this attempt of it.
pub struct Step {
    pub key: String,
    pub engine: Arc<Mutex<dyn Engine>>,
}

/// The host's ordinary imports, as an engine reaches them.
pub trait Probe {
    /// Calls the import `module` `name` with `args`, its exchange-buffer
    /// argument bytes, and waits for its result bytes.
    ///
    /// # Errors
    /// The host offers no such probe, or the call failed.
    fn probe(&mut self, module: &str, name: &str, args: &[u8]) -> io::Result<Vec<u8>>;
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

    /// The step that the call dispatched with `ticket` starts, if it starts
    /// one.
    ///
    /// # Errors
    /// The engine stopped.
    fn step(&mut self, _ticket: Ticket) -> io::Result<Option<Step>> {
        Ok(None)
    }

    /// The call dispatched with `ticket` raised the guest panic `panic`:
    /// a step's `.finish` records it as the step's end.
    ///
    /// # Errors
    /// The journal could not be written.
    fn panicked(&mut self, _call: &Call<'_>, _ticket: Ticket, _panic: &Panic) -> io::Result<()> {
        Ok(())
    }
}

/// What a run pins (`run.json`), which its start says and a resume goes on
/// with, whatever its own flags and working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    /// The identities of the package host providers it binds.
    pub providers: Vec<String>,
    /// The program's name, as the host reports it.
    pub program: String,
    /// The runtime profile's name.
    pub profile: String,
    /// The name of the engine that it runs on (`cli.durable.engine`).
    pub engine: String,
    /// The resolved grant. Its paths are absolute, so it does not depend
    /// on the directory a resume starts in.
    pub grants: crate::Grants,
    /// `--time-limit`, in milliseconds.
    pub time_limit_ms: Option<u64>,
    pub args: Vec<String>,
    pub cwd: String,
    /// The package whose manifest selected the providers, which a resume
    /// selects again there, for `entry`.
    pub package: Option<String>,
    /// The entry file that they were selected for: below `package`, or,
    /// with none, a single file's absolute path.
    pub entry: Option<String>,
}

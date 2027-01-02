//! The boundary between a Wasm instance and the native providers for
//! `hd run` on `native`, implementing the imports described by
//! `hd_host_abi` and the specification's result contracts.
//!
//! - `kind.rs` resolves each import to what runs it, and `link.rs`
//!   defines it in a linker, with a REPL journal's record and replay.
//! - `boundary.rs` is the one interception point every import, std's or
//!   a package's, is defined behind: a durable engine sees each call.
//! - `call.rs` routes each call to its provider's one entry point:
//!   `console`, `sys` (`Clock`, `Sys`, `Random`, `Args`, `Env`), `fs`,
//!   `process`, `http`, `net`, `testing::provider`, and the conformance
//!   fixtures of `profiles`.
//! - `rt.rs` runs the imports no host trait owns. `hd:rt`: `block()` waits
//!   for at least one completion and writes the completed handles to the
//!   exchange buffer; `stderr(len)` writes the buffer's first `len` bytes
//!   to standard error; `stdout(len)` holds them with `Console`'s standard
//!   output (the REPL's value line); `abort(h)` drops an operation;
//!   `panic()` starts a panic stub's report: it writes `panic: `, and the
//!   standard error written until the trap is the report a test runner
//!   reads the category and message of; `fact(len)` marks that a facts
//!   body starts, its label in the buffer, or ends (`-1`), and every
//!   panic report while one runs, the stub's or the host's own, is
//!   `fact-evaluation-failed` naming it. `hd:prim`: case mapping and the
//!   snapshot update hook.
//! - `reply.rs` reads arguments from and writes results to the exchange
//!   buffer; `offload.rs` is the `.start` and `.finish` every provider
//!   that waits on something else shares.
//! - `package.rs` indexes a module's package host contract, resolves an
//!   embedder's native providers against it, and links their root methods.
//! - `state.rs` is the per-instance `Host`: its streams, grants, deadline,
//!   reactor and provider state.
//!
//! Standard output is held until input starts, standard error is written,
//! a deadlock is reported, or the run ends.

use crate::abi::HostMethod;
use crate::runtime::reactor::now_ns;
use hd_host_abi::messages;

pub(crate) mod boundary;
pub(crate) mod call;
mod kind;
mod link;
#[cfg(unix)]
pub(crate) mod names;
pub(crate) mod offload;
pub(crate) mod output;
pub(crate) mod package;
mod reply;
mod rt;
pub(crate) mod shared_copy;
mod state;

pub use kind::supported;

/// The module and name of every import a run with `profile` defines, each
/// behind the interception point (`boundary.rs`).
#[cfg(feature = "testing")]
#[must_use]
pub fn imports(profile: crate::RuntimeProfile) -> Vec<(&'static str, String)> {
    kind::Kind::imports(profile)
}
pub use boundary::Wrapped;
#[cfg(feature = "testing")]
pub use boundary::{put_heap, region_bytes};
#[cfg(not(feature = "compiler"))]
#[allow(unused_imports)]
pub(crate) use link::define_session;
pub(crate) use link::resolve_plain;
pub use link::{deadlock, define, unsupported_message};
#[cfg(feature = "compiler")]
pub(crate) use link::{define_session, define_test};
pub(crate) use output::OutputError;
pub(crate) use reply::{Ret, deliver_batch, handle, int_arg, usize_arg};
pub use reply::{bytes, complete, guest_heap_bytes, read_native_bytes, text, write_native_bytes};
#[cfg(feature = "testing")]
pub use reply::{heap_bytes, put_bytes};
pub(crate) use state::StepHost;
pub(crate) use state::working_directory;
pub use state::{GuestMemory, Host, HostIo};

/// Why the host stopped the instance, for the driver's panic report.
#[derive(Debug)]
pub enum Stop {
    /// A host result or call that breaks the ABI: the `host-contract` panic.
    Contract(String),
    /// The program waits and nothing can wake it; already reported.
    Deadlock,
    /// The exchange buffer cannot grow: the `heap-exhausted` panic.
    HeapExhausted,
    /// The program's wall-clock deadline has elapsed.
    TimeLimit,
    /// The session's stop handle was used: an interrupted REPL input.
    Interrupted,
    /// A bug in std or the host.
    Internal(String),
    /// The program ends with this status where it is, which is no panic: a property has no
    /// more cases, or its provider says so (`native::Failure::Ended`).
    Ended(u8),
    /// A replayed input asked the host for what its record does not hold;
    /// the replay keeps the message.
    Diverged,
    /// A durable run's engine refused the call: the `durable-unsupported`
    /// panic.
    Unsupported(String),
    /// A durable resume asked for what its journal does not hold, as the
    /// message says ("diverged at row N"). The run stops with no more
    /// rows.
    Resume(String),
    /// A step instance's panic, which that instance reported: the program
    /// panics with it at the step's call (`cli.durable.step.panic`): the
    /// report after `panic: `, and the step's Wasm frames, innermost
    /// first, which the program's line table symbolizes.
    Step(String, Vec<(u32, u32)>),
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stop::Contract(m)
            | Stop::Internal(m)
            | Stop::Unsupported(m)
            | Stop::Resume(m)
            | Stop::Step(m, _) => f.write_str(m),
            Stop::Deadlock => f.write_str("deadlock"),
            Stop::HeapExhausted => f.write_str(messages::EXCHANGE),
            Stop::TimeLimit => f.write_str(messages::TIME_LIMIT),
            Stop::Interrupted => f.write_str("stopped"),
            Stop::Ended(status) => write!(f, "ended with status {status}"),
            Stop::Diverged => f.write_str("the replay diverged from its record"),
        }
    }
}

impl std::error::Error for Stop {}

/// Starts the monotonic clock, so it counts from the process's start.
pub fn start_clock() {
    let _ = now_ns();
}

/// The stop for a host method routed to a provider that does not handle
/// it: a bug in `call.rs`.
pub(crate) fn misrouted(method: &HostMethod) -> hd_engine::Error {
    Stop::Internal(format!(
        "no provider handles `{}` `{}`",
        method.trait_.module(),
        method.name
    ))
    .into()
}

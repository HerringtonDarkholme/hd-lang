//! The durable stage (`selfhost/src/durable`), an hd program: the engine of a
//! durable run and the REPL session journal (`docs/compiler/durable-runs.md`,
//! `docs/compiler/live-execution.md`). This thin adapter connects a [`Front`]
//! stage instance and optional [`Machine`] to [`hd_run::durable::Stage`]; what
//! is here carries raw bytes and decides nothing.
//!
//! cost: a job copies its operands into the stage and its answer out, about a
//! microsecond, beside the sync of tens to thousands that a recorded call waits
//! for. A call that the engine does not record makes no job but the first of
//! its import.

use std::io;
use std::sync::{Arc, Mutex};

use hd_base::wire::Reader;
use hd_run::durable::files::{self, Machine};
use hd_run::durable::{Probe, Stage};
use hd_run::journal::SharedStage;

use crate::Front;
use crate::host_abi::answer;

type Start = Box<dyn FnOnce() -> Result<Box<dyn Front>, String> + Send>;

enum Inner {
    Lazy(Option<Start>),
    Live(Box<dyn Front>),
}

struct DurableStage {
    inner: Inner,
    machine: Option<Box<dyn Machine>>,
}

impl Stage for DurableStage {
    fn ask(&mut self, job: Vec<u8>, probe: &mut dyn Probe) -> io::Result<Vec<u8>> {
        if let Inner::Lazy(start) = &mut self.inner {
            let start = start
                .take()
                .ok_or_else(|| io::Error::other("the `durable` stage already failed to start"))?;
            self.inner = Inner::Live(start().map_err(io::Error::other)?);
        }
        let Inner::Live(stage) = &mut self.inner else {
            unreachable!("initialized above")
        };
        let machine = &mut self.machine;
        let mut serve = |request: &[u8]| match (request.split_first(), machine.as_deref_mut()) {
            (Some((&files::PROBE, call)), _) => {
                let mut r = Reader::new(call);
                files::answer(probe.probe(r.str(), r.str(), r.rest()))
            }
            (_, Some(machine)) => machine.serve(request),
            (_, None) => [&[1u8][..], b"a session journal job uses no host machine"].concat(),
        };
        answer(&mut **stage, job, &mut serve).map_err(io::Error::other)
    }

    fn program(&mut self) -> &mut Vec<u8> {
        self.machine
            .as_deref_mut()
            .expect("a durable run stage holds a machine")
            .program()
    }
}

/// Wraps a `durable` stage instance and its file-system `machine` as a
/// [`Stage`] for a durable run.
#[must_use]
pub fn stage(front: Box<dyn Front>, machine: Box<dyn Machine>) -> Box<dyn Stage> {
    Box::new(DurableStage {
        inner: Inner::Live(front),
        machine: Some(machine),
    })
}

/// Wraps an already-started `durable` stage as a REPL session [`SharedStage`].
#[must_use]
pub fn session(front: Box<dyn Front>) -> SharedStage {
    Arc::new(Mutex::new(DurableStage {
        inner: Inner::Live(front),
        machine: None,
    }))
}

/// Starts the `durable` stage lazily on the first session journal job so
/// opening a REPL session pays nothing before the first input.
#[must_use]
pub fn session_lazy(
    start: impl FnOnce() -> Result<Box<dyn Front>, String> + Send + 'static,
) -> SharedStage {
    Arc::new(Mutex::new(DurableStage {
        inner: Inner::Lazy(Some(Box::new(start))),
        machine: None,
    }))
}

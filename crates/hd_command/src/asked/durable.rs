//! Durable runs (`docs/compiler/durable-runs.md`; spec "Durable Runs"), whose
//! commands are in `selfhost/src/command/{run,resume}.hd`. Directory listing,
//! cancellation, pinned provider selection, and config encoding all live in
//! `hd.hd` over `pkg.durable.runs`; here sit only the thin raw-bytes handoffs
//! to start or resume a live run on `durable.wasm`.
//!
//! Cost: a start publishes the run once and journals each call; an ordinary run
//! does none of it, and starts no stage.

use hd_base::wire::{Reader, Writer};
use hd_run::durable::files::Files;
use hd_run::durable::{Pipe, ProgramArtifact, RunRefusal, tag};

use super::build::Module;
use super::run::{self, Next};
use super::{strings, whole};
use crate::engine::DurableEngine;

/// Whether `bytes` is a Wasm-framed native OS-memory module (`hd.program`
/// custom section beginning with `hdp2`).
fn is_native_os_mem(bytes: &[u8]) -> bool {
    hd_run::sections_of(bytes, &[], &["hd.program"]).is_ok_and(|sections| {
        sections
            .iter()
            // A custom section's body starts with its name.
            .any(|(_, body)| {
                body.get(1 + "hd.program".len()..)
                    .is_some_and(|b| b.starts_with(b"hdp2"))
            })
    })
}

/// A durable run that this process runs: its pipe, which holds the run's
/// lock until it is dropped.
pub(crate) struct Held {
    pub(crate) engine: DurableEngine,
    id: String,
    /// Whether it goes on from where it stopped, so what it refuses ends the
    /// command as the refusals of `hd resume` do.
    pub(super) resumed: bool,
}

fn pipe() -> Result<Pipe, String> {
    let front = crate::selfhost::start_durable()?;
    Ok(Pipe::new(hd_stages::durable::stage(
        front,
        Box::new(Files::default()),
    )))
}

fn refusal_bytes(why: impl std::fmt::Display) -> Vec<u8> {
    let mut w = Writer {
        bytes: vec![tag::REFUSAL_BECAUSE],
    };
    w.str(&why.to_string());
    w.bytes
}

fn run_refusal_bytes(refusal: RunRefusal) -> Vec<u8> {
    match refusal {
        RunRefusal::Missing => vec![tag::REFUSAL_MISSING],
        RunRefusal::Because(why) => refusal_bytes(why),
    }
}

/// Publishes `next` as a durable run using the pre-encoded `config` bytes from
/// `hd.hd`. Gives its id and its pipe.
///
/// cost: one copy of the program, which the run then holds on disk.
pub(super) fn start(next: &Next, root: &str, config: &[u8]) -> Result<(String, Held), String> {
    let mut pipe = pipe()?;
    let program = next.module.full_metadata()?.into_owned();
    let artifact = if is_native_os_mem(&program) {
        ProgramArtifact::Native
    } else {
        ProgramArtifact::Wasm
    };
    let id = pipe
        .start_run(root, std::process::id(), program, config, artifact)
        .map_err(|e| format!("the durable run cannot start: {e}"))?
        .map_err(|why| match why {
            RunRefusal::Missing => "the durable run cannot start: no run has this id".to_owned(),
            RunRefusal::Because(why) => format!("the durable run cannot start: {why}"),
        })?;
    Ok((
        id.clone(),
        Held {
            id,
            engine: pipe.into_shared(),
            resumed: false,
        },
    ))
}

/// Makes a stopped run ready to go on as the last thing of the command, or
/// forwards the stage's raw refusal bytes directly.
pub(super) fn resume(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    let providers = if r.u8() == 0 {
        Ok(strings(r))
    } else {
        Err(r.str().to_owned())
    };
    let (cwd, setup, c) = (r.str(), r.blob(), run::libraries(r));
    let artifact = if r.at_end() {
        ProgramArtifact::Wasm
    } else {
        ProgramArtifact::from_tag(r.u8()).map_err(|e| e.to_string())?
    };
    whole(r)?;
    Ok(
        match resume_live(root, id, &providers, cwd, setup, c, artifact) {
            Ok(()) => vec![tag::REFUSAL_OK],
            Err(refusal) => refusal,
        },
    )
}

fn resume_live(
    root: &str,
    id: &str,
    providers: &Result<Vec<String>, String>,
    cwd: &str,
    setup: &[u8],
    c: Vec<crate::node::CLibrary>,
    artifact: ProgramArtifact,
) -> Result<(), Vec<u8>> {
    let mut pipe = pipe().map_err(refusal_bytes)?;
    let providers_ref = match providers {
        Ok(names) => Ok(names.as_slice()),
        Err(why) => Err(why.as_str()),
    };
    let resumed = pipe
        .resume_run(root, id, cfg!(feature = "native"), providers_ref, artifact)
        .map_err(refusal_bytes)?;
    if let Err(refusal) = resumed {
        return Err(run_refusal_bytes(refusal));
    }
    let program = pipe.take_program();
    let linked = is_native_os_mem(&program);
    std::env::set_current_dir(cwd)
        .map_err(|e| refusal_bytes(format!("its working directory `{cwd}`: {e}")))?;
    let mut module = Module::wasm(program);
    module.linked = linked;
    let mut next = run::read_next(&mut Reader::new(setup), module, c).map_err(refusal_bytes)?;
    next.durable = Some(Held {
        id: id.to_owned(),
        engine: pipe.into_shared(),
        resumed: true,
    });
    run::last(next);
    Ok(())
}

impl Held {
    /// How the run left what its journal holds, if it did.
    pub(super) fn diverged(&self) -> Option<String> {
        let engine = self.engine.lock();
        let engine = engine.unwrap_or_else(std::sync::PoisonError::into_inner);
        engine
            .diverged
            .as_deref()
            .map(|why| format!("durable run {}: {why}", self.id))
    }
}

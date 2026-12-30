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
use hd_run::durable::{NoHost, Pipe, op, read_exact, tag, unknown_tag};

use super::build::Module;
use super::run::{self, Next};
use super::{put_texts, strings, whole};
use crate::engine::DurableEngine;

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

/// Publishes `next` as a durable run using the pre-encoded `config` bytes from
/// `hd.hd`. Gives its id and its pipe.
///
/// cost: one copy of the program, which the run then holds on disk.
pub(super) fn start(next: &Next, root: &str, config: &[u8]) -> Result<(String, Held), String> {
    let pipe = pipe()?;
    let program = next.module.full_metadata()?.into_owned();
    let hash = hd_base::hash128(&program);
    pipe.set_program(program);
    let answer = pipe
        .ask_timed(
            op::START,
            |w| {
                w.str(root);
                w.u32(std::process::id());
                w.hash(hash);
                w.bytes.extend_from_slice(config);
            },
            &mut NoHost,
        )
        .map_err(|e| format!("the durable run cannot start: {e}"))?;
    pipe.set_program(Vec::new());
    let id = read_exact(&answer, |r| match r.u8() {
        tag::REFUSAL_OK => Ok(Ok(r.str().to_owned())),
        tag::REFUSAL_MISSING => Ok(Err("no run has this id".to_owned())),
        tag::REFUSAL_BECAUSE => Ok(Err(r.str().to_owned())),
        other => Err(unknown_tag("refusal", other)),
    })
    .map_err(|e| format!("the durable run cannot start: {e}"))?
    .map_err(|why| format!("the durable run cannot start: {why}"))?;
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
    whole(r)?;
    Ok(match resume_live(root, id, &providers, cwd, setup, c) {
        Ok(()) => vec![tag::REFUSAL_OK],
        Err(refusal) => refusal,
    })
}

fn resume_live(
    root: &str,
    id: &str,
    providers: &Result<Vec<String>, String>,
    cwd: &str,
    setup: &[u8],
    c: Vec<crate::node::CLibrary>,
) -> Result<(), Vec<u8>> {
    let mut pipe = pipe().map_err(refusal_bytes)?;
    let answer = pipe
        .ask_timed(
            op::RESUME,
            |w| {
                w.str(root);
                w.str(id);
                w.u8(u8::from(cfg!(feature = "native")));
                w.u8(u8::from(providers.is_err()));
                match providers {
                    Ok(names) => put_texts(w, names),
                    Err(why) => w.str(why),
                }
            },
            &mut NoHost,
        )
        .map_err(refusal_bytes)?;
    if answer.first().copied() != Some(tag::REFUSAL_OK) {
        return Err(answer);
    }
    let replaying = read_exact(&answer, |r| {
        let _ok = r.u8();
        Ok(r.u8() == 1)
    })
    .map_err(refusal_bytes)?;
    pipe.set_replaying(replaying);
    let program = pipe.take_program();
    std::env::set_current_dir(cwd)
        .map_err(|e| refusal_bytes(format!("its working directory `{cwd}`: {e}")))?;
    let mut next =
        run::read_next(&mut Reader::new(setup), Module::wasm(program), c).map_err(refusal_bytes)?;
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

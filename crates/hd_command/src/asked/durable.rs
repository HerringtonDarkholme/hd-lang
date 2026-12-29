//! Durable runs (`docs/compiler/durable-runs.md`; spec "Durable Runs"), whose
//! commands are in `selfhost/src/command/{run,resume}.hd`. The directory
//! `.hd/runs/ID`, its journal and the engine that writes it are the durable
//! stage's (`selfhost/src/durable`, which `hd_stages::durable` runs), so the
//! jobs here start it, and pass on what it says.
//!
//! A start has the stage publish the run, pinning the module's bytes, the
//! resolved grants, the arguments, the working directory, the time limit, and
//! the identities of the package host providers it selected with the entry
//! whose loading selected them. The run holds its lock while it runs, and the
//! engine journals each call. A run that stops before its end (Ctrl-C, its
//! time limit, a host failure) writes no `End` row and stays resumable.
//!
//! A resume has the stage open the run, and runs its pinned program with its
//! pinned configuration from its pinned directory, replaying the journal
//! silently before it goes on live. It selects the package providers again
//! from the pinned package, which the program has loaded, and the stage refuses
//! the run unless they are the pinned ones. A package's C calls are journaled
//! as std's are.
//!
//! Cost: a start publishes the run once and journals each call; an ordinary run
//! does none of it, and starts no stage. The list reads each run's two small
//! files.

use std::path::{Path, PathBuf};

use hd_base::wire::{Reader, Writer};
use hd_host_abi::schema::Contract;
use hd_run::durable::RunConfig;
use hd_run::durable::files::Files;
use hd_stages::durable::{Durable, Refused};

use super::build::Module;
use super::run::{self, Next};
use super::whole;
use crate::engine::{DurableEngine, EngineKind};
use crate::node::CLibrary;
use crate::report::Reporter;

/// Where a run goes, and the program it starts from, whose loading selects
/// its package host providers; a resume loads it again.
pub(crate) struct Entry {
    /// The directory that holds `.hd/runs`.
    pub(crate) root: PathBuf,
    /// A package's directory; none for a file of its own.
    pub(crate) package: Option<PathBuf>,
    /// A file of the package, or an absolute path.
    pub(crate) file: String,
}

/// A durable run that this process runs: its engine, which holds the run's
/// lock until it is dropped.
pub(crate) struct Held {
    pub(crate) engine: DurableEngine,
    id: String,
    /// Whether it goes on from where it stopped, so what it refuses ends the
    /// command as the refusals of `hd resume` do.
    pub(super) resumed: bool,
}

/// The identities (`module.host.package.identity`: package host path, exact
/// version, trait path) of the package host traits that the selected C
/// libraries `c` provide.
///
/// cost: the contract's interfaces times the libraries, one per C-bound root
/// trait.
fn provider_identities(contract: Option<&Contract>, c: &[CLibrary]) -> Vec<String> {
    contract.map_or_else(Vec::new, |contract| {
        contract
            .interfaces
            .iter()
            .filter(|i| c.iter().any(|l| l.module == i.module))
            .map(|i| i.identity.to_string())
            .collect()
    })
}

/// The durable stage, on this process's files.
fn stage() -> Result<Durable, String> {
    let stage = crate::selfhost::start_durable()?;
    Ok(Durable::new(stage, Box::new(Files::default())))
}

/// Publishes `next` as a durable run. Gives its id and its engine.
///
/// cost: one copy of the program, which the run then holds on disk.
pub(super) fn start(next: &Next, entry: Entry) -> Result<(String, Held), String> {
    let contract = hd_host_abi::schema::from_wasm(&next.module.wasm)
        .map_err(|e| format!("the built host contract: {e}"))?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let config = RunConfig {
        providers: provider_identities(contract.as_ref(), &next.c),
        program: next.host.program.clone(),
        profile: "default".into(),
        engine: next.engine.name().into(),
        grants: next.host.grants.clone(),
        time_limit_ms: next.host.limits.wall_ms,
        args: next.host.args.clone(),
        cwd: text(&cwd),
        package: entry.package.as_deref().map(text),
        entry: Some(entry.file),
    };
    let program = next.module.wasm.clone();
    let (id, engine) = stage()?
        .start(&text(&entry.root), program, &config)
        .map_err(|e| format!("the durable run cannot start: {e}"))?;
    let held = Held {
        id: id.clone(),
        engine,
        resumed: false,
    };
    Ok((id, held))
}

/// Why a run is refused; nothing for one that is not.
fn put_refusal(out: &mut Writer, refusal: Result<(), Refused>) {
    match refusal {
        Ok(()) => out.u8(0),
        Err(Refused::Missing) => out.u8(1),
        Err(Refused::Because(why)) => {
            out.u8(2);
            out.str(&why);
        }
    }
}

/// The runs of a directory, oldest first.
pub(super) fn list(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = r.str();
    whole(r)?;
    stage()?.list(root).map_err(|e| e.to_string())
}

/// Marks a run cancelled.
pub(super) fn cancel(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    whole(r)?;
    stage()?.cancel(root, id).map_err(|e| e.to_string())
}

/// What selects a run's package host providers again: the entry that pinned
/// them, the sections of its program that name its traits, and its consent.
/// None for a run without them, and for one that a resume refuses.
pub(super) fn pinned(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    whole(r)?;
    let mut out = Writer::default();
    let pinned = stage()?.pinned(root, id).map_err(|e| e.to_string())?;
    let pinned = pinned.filter(|(config, _)| !config.providers.is_empty());
    let found = pinned.and_then(|(config, program)| {
        let program = std::fs::read(program).ok()?;
        Some((config.entry?, config.package, config.grants, program))
    });
    let Some((entry, package, grants, program)) = found else {
        out.u8(0);
        return Ok(out.bytes);
    };
    out.u8(1);
    super::put_text(&mut out, package.as_deref());
    out.str(&entry);
    super::build::put_said(&mut out, &program);
    let consent: Vec<_> = grants.consent.entries().collect();
    out.len_of(&consent);
    for (key, consents) in consent {
        out.str(key);
        out.u8(u8::from(!consents));
    }
    Ok(out.bytes)
}

/// Makes a stopped run ready to go on as the last thing of the command, or
/// says why it is refused.
pub(super) fn resume(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    let time_limit = (r.u8() == 1).then(|| r.u64());
    let json = r.u8() == 1;
    // What provides its package host traits, or why nothing does.
    let provided = match r.u8() {
        0 => None,
        1 => Some(Ok(run::libraries(r))),
        _ => Some(Err(r.str().to_owned())),
    };
    whole(r)?;
    let mut out = Writer::default();
    let next = resumed(root, id, provided, json);
    put_refusal(
        &mut out,
        next.map(|mut next| {
            if time_limit.is_some() {
                next.host.limits.wall_ms = time_limit;
            }
            run::last(next);
        }),
    );
    Ok(out.bytes)
}

/// The package host providers of `program`, among them `provided`, by their
/// identities, and whether it is optimized. Puts the C libraries in `c`.
fn served(
    program: &[u8],
    provided: Option<Result<Vec<CLibrary>, String>>,
    c: &mut Vec<CLibrary>,
    optimized: &mut bool,
) -> Result<Vec<String>, String> {
    let metadata = hd_host_abi::schema::module_metadata(program)
        .map_err(|e| format!("the run's program is damaged: {e}"))?;
    *optimized = metadata.opt_level == hd_driver::OptLevel::Optimized;
    let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
    if contract.is_some() {
        *c = provided
            .ok_or("the run binds package host traits, and pins no entry to select them")??;
    }
    Ok(provider_identities(contract.as_ref(), c))
}

fn resumed(
    root: &str,
    id: &str,
    provided: Option<Result<Vec<CLibrary>, String>>,
    json: bool,
) -> Result<Next, Refused> {
    let mut stage = stage()?;
    let config = stage.open(root, id)?;
    let on = EngineKind::named(&config.engine).filter(|engine| *engine != EngineKind::Node);
    let on = on.ok_or_else(|| {
        Refused::Because(format!(
            "it runs on the engine `{}`, which this hd does not have",
            config.engine
        ))
    })?;
    let program = std::mem::take(stage.program());
    let (mut c, mut optimized) = (Vec::new(), false);
    let engine = stage.go_on(served(&program, provided, &mut c, &mut optimized))?;
    if let Err(e) = std::env::set_current_dir(&config.cwd) {
        let cwd = config.cwd;
        return Err(Refused::Because(format!(
            "its working directory `{cwd}`: {e}"
        )));
    }
    Ok(Next {
        host: hd_run::HostSetup {
            grants: config.grants,
            limits: hd_run::Limits {
                wall_ms: config.time_limit_ms,
                ..crate::engine::ProgramLimits::default().into()
            },
            args: config.args,
            program: config.program,
        },
        engine: on,
        optimized,
        profile: None,
        reporter: Reporter::stderr(json),
        module: Module::wasm(program),
        site: None,
        c,
        durable: Some(Held {
            id: id.to_owned(),
            engine,
            resumed: true,
        }),
    })
}

impl Held {
    /// How the run left what its journal holds, if it did.
    pub(super) fn diverged(&self) -> Option<String> {
        let engine = self.engine.lock();
        let engine = engine.unwrap_or_else(std::sync::PoisonError::into_inner);
        engine
            .diverged()
            .map(|why| format!("durable run {}: {why}", self.id))
    }
}

//! Durable runs (`docs/compiler/durable-runs.md`; spec "Durable Runs"), whose
//! commands are in `selfhost/src/command/{run,resume}.hd`. The directory
//! `.hd/runs/ID` and its journal are the engine's (`hd_run::runs`,
//! `hd_run::durable`), so the jobs here work on them, and say what they hold.
//!
//! A start publishes the run (`hd_run::runs::publish`), pinning the module's
//! bytes, the resolved grants, the arguments, the working directory, the time
//! limit, and the identities of the package host providers it selected with
//! the entry whose loading selected them. The run holds its lock while it
//! runs, and tier 1 (`hd_run::durable::Tier1`) journals each call. A run that
//! stops before its end (Ctrl-C, its time limit, a host failure) writes no
//! `End` row and stays resumable.
//!
//! A resume opens the run (`hd_run::runs::open_with`) and runs its pinned
//! program with its pinned configuration from its pinned directory, replaying
//! the journal silently before it goes on live. It selects the package
//! providers again from the pinned package, which the program has loaded, and
//! refuses the run unless they are the pinned ones. A package's C calls are
//! journaled as std's are.
//!
//! Cost: a start publishes the run once (`hd_run::runs`) and journals each
//! call; an ordinary run does none of it. The list reads each run's two small
//! files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hd_base::wire::{Reader, Writer};
use hd_host_abi::schema::Contract;
use hd_run::durable::{End, Tier1};
use hd_run::runs::{self, Identity, Os, RunError, Status, Storage};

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

/// A durable run that this process runs: its engine, and its lock, held until
/// the run ends.
pub(crate) struct Held {
    pub(crate) engine: DurableEngine,
    id: String,
    /// Whether it goes on from where it stopped, so what it refuses ends the
    /// command as the refusals of `hd resume` do.
    pub(super) resumed: bool,
    _lock: <Os as Storage>::Lock,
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

/// Publishes `next` as a durable run. Gives its id, its engine and its lock.
pub(super) fn start(next: &Next, entry: Entry) -> Result<(String, Held), String> {
    let contract = crate::host_contract(&next.module.wasm)?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let origin = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    // The start and this process tell runs apart; a clash fails to
    // publish rather than sharing a directory.
    let mut seed = origin.as_nanos().to_le_bytes().to_vec();
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    seed.extend_from_slice(cwd.to_string_lossy().as_bytes());
    let id = hd_base::hash128(&seed).0;
    let config = runs::RunConfig {
        identity: Identity::current(provider_identities(contract.as_ref(), &next.c)),
        program: next.host.program.clone(),
        profile: "default".into(),
        grants: next.host.grants.clone(),
        time_limit_ms: next.host.limits.wall_ms,
        args: next.host.args.clone(),
        cwd,
        package: entry.package,
        entry: Some(entry.file),
        origin_ns: u64::try_from(origin.as_nanos()).unwrap_or(u64::MAX),
    };
    let run = runs::publish(&mut Os, &entry.root, id, &next.module.wasm, &config)
        .map_err(|e| format!("the durable run cannot start: {e}"))?;
    let (journal, lock) = run.into_parts();
    let id = runs::id_text(id);
    let held = Held {
        id: id.clone(),
        engine: Arc::new(Mutex::new(Tier1::new(journal))),
        resumed: false,
        _lock: lock,
    };
    Ok((id, held))
}

/// The directory that holds `.hd/runs`, and a run's id.
fn named<'a>(r: &mut Reader<'a>) -> Result<(&'a Path, u128), String> {
    let root = Path::new(r.str());
    let id = runs::parse_id(r.str()).ok_or("a malformed run id")?;
    Ok((root, id))
}

/// Why a run is refused; nothing for one that is not.
fn put_refusal(out: &mut Writer, refusal: Result<(), RunError>) {
    match refusal {
        Ok(()) => out.u8(0),
        Err(RunError::Missing) => out.u8(1),
        Err(e) => {
            out.u8(2);
            out.str(&e.to_string());
        }
    }
}

/// The runs of a directory, oldest first.
pub(super) fn list(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = Path::new(r.str());
    whole(r)?;
    // A provider is selected only when a resume opens the run.
    let serves = Identity::current(Vec::new());
    let listed = runs::list(&mut Os, root, &serves).map_err(|e| e.to_string())?;
    let mut out = Writer::default();
    out.len_of(&listed);
    for run in &listed {
        out.str(&runs::id_text(run.id));
        out.str(&run.program);
        out.u64(run.started_ns);
        out.u64(run.rows as u64);
        match &run.status {
            Status::Stopped => out.u8(0),
            Status::Running(pid) => {
                out.u8(1);
                out.u64(pid.unwrap_or(0).into());
            }
            Status::Cancelled => out.u8(2),
            Status::Finished(End::Exit(code)) => {
                out.u8(3);
                out.u64((*code).into());
            }
            Status::Finished(End::Panic(panic)) => {
                out.u8(4);
                out.str(&panic.category);
            }
            Status::Incompatible(why) => {
                out.u8(5);
                out.str(why);
            }
            Status::Corrupt(why) => {
                out.u8(6);
                out.str(why);
            }
        }
    }
    Ok(out.bytes)
}

/// Marks a run cancelled.
pub(super) fn cancel(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = named(r)?;
    whole(r)?;
    let mut out = Writer::default();
    put_refusal(&mut out, runs::cancel(&mut Os, root, id));
    Ok(out.bytes)
}

/// What selects a run's package host providers again: the entry that pinned
/// them, the sections of its program that name its traits, and its consent.
/// None for a run without them, and for one that a resume refuses.
pub(super) fn pinned(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = named(r)?;
    whole(r)?;
    let mut out = Writer::default();
    let config = runs::config(&mut Os, root, id);
    let config = config.filter(|config| !config.identity.providers.is_empty());
    let found = config.and_then(|config| {
        let program = std::fs::read(runs::run_dir(root, id).join("program.wasm")).ok()?;
        let metadata = hd_host_abi::schema::module_metadata(&program).ok()?;
        Some((config.entry?, config.package, config.grants, metadata))
    });
    let Some((entry, package, grants, metadata)) = found else {
        out.u8(0);
        return Ok(out.bytes);
    };
    out.u8(1);
    super::put_text(
        &mut out,
        package.as_deref().map(Path::to_string_lossy).as_deref(),
    );
    out.str(&entry);
    out.blob(&metadata.contract.unwrap_or_default().encode());
    out.blob(&hd_host_abi::c::encode(&metadata.c_tables));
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
    let (root, id) = named(r)?;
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

fn resumed(
    root: &Path,
    id: u128,
    provided: Option<Result<Vec<CLibrary>, String>>,
    json: bool,
) -> Result<Next, RunError> {
    let mut c = Vec::new();
    let mut optimized = false;
    let opened = runs::open_with(&mut Os, root, id, |_, program| {
        let metadata = hd_host_abi::schema::module_metadata(program)
            .map_err(|e| format!("the run's program is damaged: {e}"))?;
        optimized = metadata.opt_level == hd_driver::OptLevel::Optimized;
        let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
        if contract.is_some() {
            c = provided
                .ok_or("the run binds package host traits, and pins no entry to select them")??;
        }
        Ok(Identity::current(provider_identities(
            contract.as_ref(),
            &c,
        )))
    })?;
    if let Some(missing) = crate::engine::NO_WASMTIME {
        return Err(RunError::Mismatch(missing.into()));
    }
    let config = opened.run.config.clone();
    if let Err(e) = std::env::set_current_dir(&config.cwd) {
        let cwd = config.cwd.display();
        return Err(RunError::Mismatch(format!(
            "its working directory `{cwd}`: {e}"
        )));
    }
    let (writer, lock) = opened.run.into_parts();
    // Durable time continues from the run's start (`cli.resume.time.monotonic`).
    let origin = UNIX_EPOCH + Duration::from_nanos(config.origin_ns);
    let engine = Tier1::resume(&opened.journal, writer, origin)
        .map_err(|e| RunError::Corrupt(e.to_string()))?;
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
        engine: EngineKind::Wasmtime,
        optimized,
        profile: None,
        reporter: Reporter::stderr(json),
        module: Module::wasm(opened.program),
        providers: Vec::new(),
        c,
        durable: Some(Held {
            id: runs::id_text(id),
            engine: Arc::new(Mutex::new(engine)),
            resumed: true,
            _lock: lock,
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

//! Durable runs on the command line (`docs/future-work/DURABLE_EXECUTION.md`,
//! decision 8 and Appendix E): `hd --durable FILE [-- ARGS]` and
//! `hd run --durable [NAME]` start one, and `hd resume [ID]` continues
//! it, with `--list`, `--cancel ID` and `--format json`.
//!
//! A start publishes the run under `.hd/runs` (`hd_run::runs::publish`),
//! pinning the module's bytes, the resolved grants, the arguments, the
//! working directory, the time limit, and the identities of the package
//! host providers it selected with the entry whose loading selected
//! them. It prints its id on standard error before the program's first
//! host call. The run holds its lock
//! while it runs, and tier 1 (`hd_run::durable::Tier1`) journals each
//! call. A run that stops before its end (Ctrl-C, its time limit, a host
//! failure) writes no `End` row and stays resumable.
//!
//! `hd resume` opens the run (`hd_run::runs::open`), the given one or the
//! stopped one that started last, and runs its pinned program with its
//! pinned configuration from its pinned directory, replaying the journal
//! silently before it goes on live. It selects the package providers
//! again from the pinned package, and refuses the run unless they are
//! the pinned ones. A package's C calls are journaled as std's are. Only `--time-limit` may change; a
//! `--cap` is refused. A resume ends with the program's status. A refusal
//! (missing, running, finished, cancelled, needing another hd, damaged)
//! exits 1 with one diagnostic, as a divergence does.
//!
//! `.hd/runs` is under the package root at or above the working
//! directory, or under the working directory outside a package.
//!
//! Cost: a start publishes the run once (`hd_run::runs`) and journals
//! each call; an ordinary run does none of it. `--list` reads each run's
//! two small files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use hd_run::durable::{End, Tier1};
use hd_run::runs::{self, Identity, Listed, Os, RunError, Status, Storage};
use hd_run::{HostSetup, Outcome};

use crate::engine::{self, DurableEngine, EngineKind};
use crate::report::Reporter;
use crate::{Flag, Flags, HD_FAILURE, disk};

/// The program a durable run starts from, whose loading selects its
/// package host providers; a resume loads it again.
pub(crate) enum Entry {
    /// The package at this directory, with this package-relative entry
    /// file, as `hd run` loads it.
    Package(PathBuf, String),
    /// A single file, by its absolute path, as `hd FILE` loads it.
    File(PathBuf),
}

/// The exit status of a refusal (Appendix E).
const REFUSED: u8 = 1;

/// A durable run this process runs: its engine, and its lock, held
/// until the run ends.
pub(crate) struct Held {
    pub(crate) engine: DurableEngine,
    _lock: <Os as Storage>::Lock,
}

/// The directory `.hd/runs` is under, for the working directory `cwd`.
fn root(cwd: &Path) -> PathBuf {
    disk::package_root(cwd).unwrap_or_else(|| cwd.to_path_buf())
}

/// What this hd serves before any provider is selected: its journal
/// format and host ABI, which `--list` checks.
fn serves() -> Identity {
    Identity::current(Vec::new())
}

/// Why a module cannot run durably here: another engine, since only the
/// Wasmtime host journals, or a native artifact, whose bytes are not the
/// module a resume runs.
pub(crate) fn refusal(engine: EngineKind, native: bool) -> Option<String> {
    if engine != EngineKind::Wasmtime {
        return Some("a durable run runs on wasmtime; add `--engine wasmtime`".into());
    }
    native.then(|| "a durable run runs a Wasm module, not a native artifact".into())
}

/// The identities (`module.host.package.identity`: package host path,
/// exact version, trait path) of the package host traits the selected C
/// libraries `c` provide. Cost: the contract's interfaces times the
/// libraries, one per C-bound root trait.
pub(crate) fn provider_identities(
    contract: Option<&hd_host_abi::schema::Contract>,
    c: &[crate::node::CLibrary],
) -> Vec<String> {
    contract.map_or_else(Vec::new, |contract| {
        contract
            .interfaces
            .iter()
            .filter(|i| c.iter().any(|l| l.module == i.module))
            .map(|i| i.identity.to_string())
            .collect()
    })
}

/// Publishes a durable run of `wasm` with `host`'s configuration and the
/// identities of the package providers loading `entry` selected; prints
/// its id, and returns its engine and lock.
pub(crate) fn start(
    wasm: &[u8],
    host: &HostSetup,
    (providers, entry): (Vec<String>, Entry),
    json: bool,
) -> Result<Held, String> {
    let (package, entry) = match entry {
        Entry::Package(dir, file) => (Some(dir), file),
        Entry::File(path) => (None, path.to_string_lossy().into_owned()),
    };
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let origin = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let origin_ns = u64::try_from(origin.as_nanos()).unwrap_or(u64::MAX);
    // The start and this process tell runs apart; a clash fails to
    // publish rather than sharing a directory.
    let mut seed = origin.as_nanos().to_le_bytes().to_vec();
    seed.extend_from_slice(&std::process::id().to_le_bytes());
    seed.extend_from_slice(cwd.to_string_lossy().as_bytes());
    let id = hd_base::hash128(&seed).0;
    let config = runs::RunConfig {
        identity: Identity::current(providers),
        program: host.program.clone(),
        profile: "default".into(),
        grants: host.grants.clone(),
        time_limit_ms: host.limits.wall_ms,
        args: host.args.clone(),
        cwd: cwd.clone(),
        package,
        entry: Some(entry),
        origin_ns,
    };
    let run = runs::publish(&mut Os, &root(&cwd), id, wasm, &config)
        .map_err(|e| format!("the durable run cannot start: {e}"))?;
    announce(id, json);
    let (journal, lock) = run.into_parts();
    Ok(Held {
        engine: Arc::new(Mutex::new(Tier1::new(journal))),
        _lock: lock,
    })
}

/// Prints a new run's id on standard error.
fn announce(id: u128, json: bool) {
    let id = runs::id_text(id);
    if json {
        eprintln!("{}", serde_json::json!({ "kind": "run", "id": id }));
    } else {
        eprintln!("durable run {id}; continue it with `hd resume {id}`");
    }
}

/// A command line `hd resume` does not take.
enum Wrong {
    /// A usage error, status 101 (`cli.exit.hd-failure`).
    Usage(String),
    /// `--cap`, refused with status 1 (`cli.resume.cap`).
    Cap,
}

/// The words of `hd resume`.
struct Words {
    id: Option<String>,
    list: bool,
    cancel: bool,
    json: bool,
    time_limit: Option<u64>,
}

/// The words of `hd resume`, or why not: a usage error, or the refusal
/// of `--cap` (`cli.resume.cap`).
fn words(args: &[OsString]) -> Result<Words, Wrong> {
    let mut w = Words {
        id: None,
        list: false,
        cancel: false,
        json: false,
        time_limit: None,
    };
    let mut flags = Flags::default();
    let mut i = 0;
    while i < args.len() {
        if flags
            .take(args, &mut i, &[Flag::Format, Flag::TimeLimit])
            .map_err(Wrong::Usage)?
        {
            continue;
        }
        let text = args[i].to_string_lossy();
        match text.as_ref() {
            "--list" => w.list = true,
            "--cancel" => w.cancel = true,
            cap if cap == "--cap" || cap.starts_with("--cap=") => {
                return Err(Wrong::Cap);
            }
            flag if flag.starts_with('-') => {
                return Err(Wrong::Usage(format!("`hd resume` has no option `{flag}`")));
            }
            id if w.id.is_none() => w.id = Some(id.to_owned()),
            _ => return Err(Wrong::Usage("`hd resume` takes at most one run ID".into())),
        }
        i += 1;
    }
    (w.json, w.time_limit) = (flags.json, flags.limits.wall_ms);
    if w.list && (w.cancel || w.id.is_some() || w.time_limit.is_some()) {
        return Err(Wrong::Usage(
            "`hd resume --list` takes no run ID and no other option".into(),
        ));
    }
    if w.cancel && (w.id.is_none() || w.time_limit.is_some()) {
        return Err(Wrong::Usage(
            "`hd resume --cancel` takes one run ID and no other option".into(),
        ));
    }
    Ok(w)
}

/// `hd resume [ID] [--time-limit DURATION]`, `hd resume --list` and
/// `hd resume --cancel ID`, each with `--format json`.
pub(crate) fn command(args: &[OsString]) -> ExitCode {
    let w = match words(args) {
        Ok(w) => w,
        Err(Wrong::Usage(e)) => return crate::fail(&e),
        Err(Wrong::Cap) => {
            return refuse(
                &mut Reporter::stderr(false),
                "`hd resume` takes no `--cap`: a durable run keeps the grant it started with",
            );
        }
    };
    let mut rep = Reporter::stderr(w.json);
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => return rep.fail(&e.to_string()),
    };
    let root = root(&cwd);
    if w.list {
        return list(&root, w.json, &mut rep);
    }
    let id = match chosen(&root, w.id.as_deref()) {
        Ok(id) => id,
        Err(e) => return refuse(&mut rep, &e),
    };
    if w.cancel {
        return match runs::cancel(&mut Os, &root, id) {
            Ok(()) => {
                if !w.json {
                    eprintln!("cancelled durable run {}", runs::id_text(id));
                }
                ExitCode::SUCCESS
            }
            Err(e) => refuse(&mut rep, &refused(id, &e)),
        };
    }
    resume(&root, id, w.time_limit, &mut rep)
}

/// The run `id` names, or else the stopped run under `root` that started
/// last.
fn chosen(root: &Path, id: Option<&str>) -> Result<u128, String> {
    if let Some(text) = id {
        return runs::parse_id(text)
            .ok_or_else(|| format!("`{text}` is no run id; `hd resume --list` lists the runs"));
    }
    let listed = runs::list(&mut Os, root, &serves()).map_err(|e| e.to_string())?;
    runs::latest_stopped(&listed).ok_or_else(|| {
        let shown = root.join(runs::RUNS);
        format!("no stopped durable run is in `{}`", shown.display())
    })
}

/// The refusal of run `id` for `e`.
fn refused(id: u128, e: &RunError) -> String {
    let id = runs::id_text(id);
    match e {
        RunError::Missing => format!("no durable run has the id {id}"),
        e => format!("durable run {id}: {e}"),
    }
}

fn refuse(rep: &mut Reporter, message: &str) -> ExitCode {
    rep.diag(&crate::report::Diag::error(None, message));
    rep.finish(REFUSED)
}

/// Resumes run `id` under `root`, with `--time-limit` `time_limit`.
fn resume(root: &Path, id: u128, time_limit: Option<u64>, rep: &mut Reporter) -> ExitCode {
    let mut c_libraries = Vec::new();
    let mut level = hd_driver::OptLevel::Dev;
    let opened = runs::open_with(&mut Os, root, id, |config, program| {
        let metadata = hd_host_abi::schema::module_metadata(program)
            .map_err(|e| format!("the run's program is damaged: {e}"))?;
        level = metadata.opt_level;
        c_libraries = providers(config, metadata.contract.as_ref(), program)?;
        let contract = metadata.contract.as_ref();
        Ok(Identity::current(provider_identities(
            contract,
            &c_libraries,
        )))
    });
    let runs::Resumed {
        run,
        program,
        journal,
    } = match opened {
        Ok(resumed) => resumed,
        Err(e) => return refuse(rep, &refused(id, &e)),
    };
    let config = run.config.clone();
    if let Err(e) = std::env::set_current_dir(&config.cwd) {
        return refuse(
            rep,
            &format!(
                "the run's working directory `{}`: {e}",
                config.cwd.display()
            ),
        );
    }
    let (writer, _lock) = run.into_parts();
    // Durable time continues from the run's start (`cli.resume.time.monotonic`).
    let origin = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(config.origin_ns);
    let engine: DurableEngine = match Tier1::resume(&journal, writer, origin) {
        Ok(engine) => Arc::new(Mutex::new(engine)),
        Err(e) => return refuse(rep, &refused(id, &RunError::Corrupt(e.to_string()))),
    };
    let host = HostSetup {
        grants: config.grants,
        limits: engine::ProgramLimits {
            wall_ms: time_limit.or(config.time_limit_ms),
        }
        .into(),
        args: config.args,
        program: config.program,
    };
    let ran = engine::run(
        EngineKind::Wasmtime,
        level,
        hd_run::artifact::Image::Wasm(&program),
        &host,
        (&[], &c_libraries),
        None,
        Some(&engine),
    );
    // A divergence is the resume's refusal, however the program then
    // ended (`cli.resume.diverged`): one diagnostic, status 1.
    let diverged = engine
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .diverged()
        .map(str::to_owned);
    if let Some(message) = diverged {
        return refuse(
            rep,
            &format!("durable run {}: {message}", runs::id_text(id)),
        );
    }
    match ran {
        Ok((Outcome::Exit(code), _)) => rep.finish(code),
        Ok((Outcome::Panic(p), _)) => {
            eprintln!("panic: {}: {}", p.category, p.message);
            rep.finish(HD_FAILURE)
        }
        Ok((Outcome::Internal(e), _)) => rep.fail(&e),
        // A refusal the run reached: its journal.
        Err(e) => refuse(rep, &e),
    }
}

/// The C libraries that provide the package host traits of the pinned
/// `program`, selected again by loading the run's pinned entry, as the
/// start loaded it, with its pinned grant (`cli.host.c.file`).
fn providers(
    config: &runs::RunConfig,
    contract: Option<&hd_host_abi::schema::Contract>,
    program: &[u8],
) -> Result<Vec<crate::node::CLibrary>, String> {
    let Some(contract) = contract.filter(|c| !c.interfaces.is_empty()) else {
        return Ok(Vec::new());
    };
    let (tables, _) = crate::host_c_tables(program)?;
    let loaded = match (&config.package, &config.entry) {
        (Some(package), Some(entry)) => disk::load_package(package, entry)?,
        (None, Some(file)) => disk::load_file(Path::new(file))?,
        _ => {
            return Err(
                "the run binds package host traits, and pins no entry to select them".into(),
            );
        }
    };
    crate::node::select(
        EngineKind::Wasmtime,
        Some(contract),
        &tables,
        crate::node::ProviderSource::Package(Some(&loaded)),
        &config.grants,
    )
    .map(|(_, c)| c)
    .map_err(|refusal| refusal.message().to_owned())
}

/// `hd resume --list`: the runs under `root`, oldest first.
fn list(root: &Path, json: bool, rep: &mut Reporter) -> ExitCode {
    let listed = match runs::list(&mut Os, root, &serves()) {
        Ok(listed) => listed,
        Err(e) => return refuse(rep, &e.to_string()),
    };
    if json {
        // JSON lines (`cli.resume.list.json`): one `run` object per run.
        for l in &listed {
            let mut row = serde_json::json!({
                "kind": "run",
                "id": runs::id_text(l.id),
                "program": l.program,
                "started": utc(l.started_ns),
                "rows": l.rows,
            });
            let (word, detail) = match &l.status {
                Status::Running(pid) => ("running", pid.map(|p| ("process", p.into()))),
                Status::Stopped => ("stopped", None),
                Status::Cancelled => ("cancelled", None),
                Status::Finished(End::Exit(code)) => ("finished", Some(("exit", (*code).into()))),
                Status::Finished(End::Panic(p)) => {
                    ("finished", Some(("panic", p.category.clone().into())))
                }
                Status::Incompatible(m) => ("incompatible", Some(("reason", m.clone().into()))),
                Status::Corrupt(m) => ("corrupt", Some(("reason", m.clone().into()))),
            };
            row["status"] = word.into();
            if let Some((key, value)) = detail {
                row[key] = value;
            }
            println!("{row}");
        }
    } else {
        for Listed {
            id,
            program,
            started_ns,
            status: s,
            rows,
        } in &listed
        {
            println!(
                "{}  {program}  {}  {}  {rows} rows",
                runs::id_text(*id),
                utc(*started_ns),
                status(s)
            );
        }
    }
    ExitCode::SUCCESS
}

/// A run's status as `--list` shows it.
fn status(status: &Status) -> String {
    match status {
        Status::Running(Some(pid)) => format!("running (process {pid})"),
        Status::Running(None) => "running".into(),
        Status::Stopped => "stopped".into(),
        Status::Cancelled => "cancelled".into(),
        Status::Finished(End::Exit(code)) => format!("finished (status {code})"),
        Status::Finished(End::Panic(p)) => format!("finished (panic: {})", p.category),
        Status::Incompatible(m) => format!("incompatible: {m}"),
        Status::Corrupt(m) => format!("corrupt: {m}"),
    }
}

/// `ns` since the Unix epoch as UTC, `YYYY-MM-DDTHH:MM:SSZ`, by Howard
/// Hinnant's `civil_from_days`.
fn utc(ns: u64) -> String {
    let secs = ns / 1_000_000_000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_reads_the_epoch_and_a_leap_day() {
        assert_eq!(super::utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            super::utc(951_782_400_000_000_000 + 3_723_000_000_000),
            "2000-02-29T01:02:03Z"
        );
    }
}

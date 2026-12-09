//! A durable run's directory (`docs/future-work/DURABLE_EXECUTION.md`,
//! "The run directory"): `.hd/runs/<id>/`, published before the run's
//! first host call. It is the durable engine's, not a host's, so every
//! host reuses it. It holds:
//! - `program.wasm`, the exact bytes that run;
//! - `run.json`, the run's pinned identity and configuration ([`RunConfig`]);
//! - `journal`, append-only ([`crate::durable`]);
//! - `lock`, which the process that runs it holds exclusively, with its pid.
//!
//! [`publish`] writes it as a temporary directory beside its final name,
//! syncs each file and then the directory, renames it into place, and
//! syncs `.hd/runs` and the parent of each directory it created. A
//! rename is not durable until its parent is synced, so the run exists
//! only once the last sync returns. A crash before that leaves no run, or
//! a whole unstarted one, and no host call has run. Then it takes the lock
//! and opens the journal to append. [`open`] takes the lock,
//! checks the pinned identity and program bytes, and reads the journal
//! strictly. It cuts a torn tail, syncs the cut, and continues the
//! journal.
//!
//! Every file and directory call goes through [`Storage`], so tests can
//! fail or crash at each one. [`Os`] (`sys`) is the operating system's.
//!
//! References: the publication order is the one SQLite and Git use for a
//! new file (write, sync, rename, sync the directory), since `fsync(2)`
//! of a file does not make its directory entry durable. It differs in
//! syncing every ancestor directory it created, so a fresh `.hd` survives
//! power loss too. Restate and Temporal pin a run to its deployment or
//! build id. Here the program bytes themselves are pinned, with their hash
//! in `run.json`.
//!
//! Cost: publication writes the program once plus a few hundred bytes,
//! with four file syncs and two to four directory syncs. An append writes
//! its row and nothing else ([`crate::durable::Writer`]). [`open`] reads
//! each file once.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::durable::{self, Journal, Sink, Writer};
use crate::{Consent, GrantValue, Grants, Limit};

mod sys;

pub use sys::Os;

/// Where runs live under a project's root.
pub const RUNS: &str = ".hd/runs";

/// The format number of `run.json`.
pub const CONFIG_FORMAT: u64 = 1;

/// What an hd serves. A run whose pinned identity needs more is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The journal format ([`durable::FORMAT`]).
    pub journal: u64,
    /// The host ABI (`hd_host_abi::RUNTIME_ABI_REVISION`).
    pub abi: u32,
    /// The package providers the program binds, by their identities.
    pub providers: Vec<String>,
}

impl Identity {
    /// This hd's journal format and host ABI, with `providers`.
    #[must_use]
    pub fn current(providers: Vec<String>) -> Identity {
        Identity {
            journal: durable::FORMAT,
            abi: hd_host_abi::RUNTIME_ABI_REVISION,
            providers,
        }
    }
}

/// A run's pinned configuration, as `run.json` holds it. A resume runs
/// with it, whatever its own flags and working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    pub identity: Identity,
    /// The program's name, as the host reports it.
    pub program: String,
    /// The runtime profile's name.
    pub profile: String,
    /// The resolved grant. Its paths are absolute, so it does not depend
    /// on the directory a resume starts in.
    pub grants: Grants,
    /// `--time-limit`, in milliseconds.
    pub time_limit_ms: Option<u64>,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The run's start, in nanoseconds since the Unix epoch: durable
    /// time's origin.
    pub origin_ns: u64,
}

/// Why a run cannot be published or opened.
#[derive(Debug)]
pub enum RunError {
    /// A file system call failed. A published run stays resumable.
    Io(io::Error),
    /// No run has this id.
    Missing,
    /// Another process holds the run's lock: its pid, when it wrote one.
    Locked(Option<u32>),
    /// The run needs another journal format, host ABI or provider, or its
    /// program bytes are not the ones `run.json` pins.
    Mismatch(String),
    /// `run.json` or the journal is damaged: refused, and left unchanged.
    Corrupt(String),
    /// The run ended: its journal holds its `End` row.
    Finished,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Io(e) => write!(f, "the run directory cannot be written: {e}"),
            RunError::Missing => f.write_str("no run has this id"),
            RunError::Locked(Some(pid)) => write!(f, "the run is running in process {pid}"),
            RunError::Locked(None) => f.write_str("the run is running in another process"),
            RunError::Mismatch(m) | RunError::Corrupt(m) => f.write_str(m),
            RunError::Finished => f.write_str("the run has finished"),
        }
    }
}

impl std::error::Error for RunError {}

impl From<io::Error> for RunError {
    fn from(e: io::Error) -> RunError {
        RunError::Io(e)
    }
}

/// A file of a run directory, open to append.
pub trait RunFile: Sink {
    /// Cuts the file to `len` bytes; appends continue there.
    fn truncate(&mut self, len: u64) -> io::Result<()>;
}

/// The file system calls a run directory makes.
pub trait Storage {
    type File: RunFile;
    /// A held lock, released when it drops.
    type Lock;
    fn exists(&mut self, path: &Path) -> bool;
    /// A new directory, mode `0700`; an existing one is an error.
    fn create_dir(&mut self, path: &Path) -> io::Result<()>;
    /// A new, empty file, mode `0600`, open to append; an existing one is
    /// an error.
    fn create_file(&mut self, path: &Path) -> io::Result<Self::File>;
    /// An existing file, open to append.
    fn open_file(&mut self, path: &Path) -> io::Result<Self::File>;
    fn read(&mut self, path: &Path) -> io::Result<Vec<u8>>;
    /// Makes the directory's entries durable.
    fn sync_dir(&mut self, path: &Path) -> io::Result<()>;
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    /// Takes the exclusive lock of the existing file `path` and writes
    /// `pid` in it, or answers `None` when another process holds it.
    fn try_lock(&mut self, path: &Path, pid: u32) -> io::Result<Option<Self::Lock>>;
}

/// A run this process holds: its id, directory and pinned configuration,
/// and its journal, to which every host call's rows are appended.
pub struct Run<S: Storage> {
    pub id: u128,
    pub dir: PathBuf,
    pub config: RunConfig,
    pub journal: Writer<S::File>,
    /// Held while the run is: dropping it releases the lock.
    _lock: S::Lock,
}

impl<S: Storage> std::fmt::Debug for Run<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run")
            .field("id", &id_text(self.id))
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

/// A run [`open`] continues: the run, its pinned program bytes, and the
/// journal its replay serves.
#[derive(Debug)]
pub struct Resumed<S: Storage> {
    pub run: Run<S>,
    pub program: Vec<u8>,
    pub journal: Journal,
}

/// A run id as its directory names it: 32 lowercase hex digits.
#[must_use]
pub fn id_text(id: u128) -> String {
    format!("{id:032x}")
}

/// The run a directory name names, or `None` for another name, such as a
/// temporary directory's.
#[must_use]
pub fn parse_id(text: &str) -> Option<u128> {
    if text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        u128::from_str_radix(text, 16).ok()
    } else {
        None
    }
}

/// The directory of run `id` under the project root `root`.
#[must_use]
pub fn run_dir(root: &Path, id: u128) -> PathBuf {
    root.join(RUNS).join(id_text(id))
}

/// Publishes run `id` of `program` with `config` under `root`, durably,
/// and takes its lock: the run, whose journal holds its `Header` row.
/// Dispatch no host call before this returns. On an error, nothing is
/// published, or the whole run is, unstarted.
pub fn publish<S: Storage>(
    storage: &mut S,
    root: &Path,
    id: u128,
    program: &[u8],
    config: &RunConfig,
) -> Result<Run<S>, RunError> {
    // `.hd` and `.hd/runs`, each made here unless it exists.
    let mut created = Vec::new();
    let mut runs = root.to_path_buf();
    for part in Path::new(RUNS) {
        runs.push(part);
        if !storage.exists(&runs) {
            storage.create_dir(&runs)?;
            created.push(runs.clone());
        }
    }
    let temp = runs.join(format!(".tmp-{}", id_text(id)));
    storage.create_dir(&temp)?;
    let text = config_json(id, program, config);
    for (name, bytes) in [
        ("program.wasm", program),
        ("run.json", text.as_bytes()),
        ("lock", &[][..]),
    ] {
        let mut file = storage.create_file(&temp.join(name))?;
        file.append(bytes)?;
        file.sync()?;
    }
    // The journal's `Header` row, synced. Every file closes before the
    // rename: Windows refuses to rename a directory with files open in it.
    Writer::create(storage.create_file(&temp.join("journal"))?, id)?;
    storage.sync_dir(&temp)?;
    let dir = runs.join(id_text(id));
    storage.rename(&temp, &dir)?;
    storage.sync_dir(&runs)?;
    // The deepest first: `.hd`'s entry for `runs`, then the root's for `.hd`.
    for made in created.iter().rev() {
        if let Some(parent) = made.parent() {
            storage.sync_dir(parent)?;
        }
    }
    // Published. Another process may take the new run first; then it
    // runs there, unstarted, and this one does not.
    let lock = storage
        .try_lock(&dir.join("lock"), std::process::id())?
        .ok_or(RunError::Locked(None))?;
    let path = dir.join("journal");
    let header =
        durable::read(&storage.read(&path)?, id).map_err(|e| RunError::Corrupt(e.to_string()))?;
    let journal = Writer::resume(storage.open_file(&path)?, id, &header)?;
    Ok(Run {
        id,
        dir,
        config: config.clone(),
        journal,
        _lock: lock,
    })
}

/// Opens run `id` under `root` to resume it, as an hd that serves
/// `serves`. It takes the run's lock, checks `run.json` and the program
/// bytes, reads the journal strictly, and cuts and syncs a torn tail. A
/// run that is locked, finished, damaged or needs another hd is refused,
/// and nothing in it changes.
pub fn open<S: Storage>(
    storage: &mut S,
    root: &Path,
    id: u128,
    serves: &Identity,
) -> Result<Resumed<S>, RunError> {
    let dir = run_dir(root, id);
    if !storage.exists(&dir) {
        return Err(RunError::Missing);
    }
    let lock_path = dir.join("lock");
    let Some(lock) = storage.try_lock(&lock_path, std::process::id())? else {
        let holder = storage.read(&lock_path)?;
        let pid = std::str::from_utf8(&holder)
            .ok()
            .and_then(|t| t.trim().parse().ok());
        return Err(RunError::Locked(pid));
    };
    let (pinned, program_hash, config) = parse_config(&storage.read(&dir.join("run.json"))?)
        .ok_or_else(|| RunError::Corrupt("`run.json` does not parse".into()))?;
    if pinned != id {
        return Err(RunError::Corrupt(format!(
            "`run.json` names run {}, not {}",
            id_text(pinned),
            id_text(id)
        )));
    }
    check_identity(&config.identity, serves)?;
    let program = storage.read(&dir.join("program.wasm"))?;
    if hd_base::hash128(&program).0 != program_hash {
        return Err(RunError::Mismatch(
            "`program.wasm` is not the program `run.json` pins".into(),
        ));
    }
    let path = dir.join("journal");
    let journal =
        durable::read(&storage.read(&path)?, id).map_err(|e| RunError::Corrupt(e.to_string()))?;
    if journal.ended() {
        return Err(RunError::Finished);
    }
    let mut file = storage.open_file(&path)?;
    if journal.torn() > 0 {
        file.truncate(journal.valid_len() as u64)?;
        file.sync()?;
    }
    let writer = Writer::resume(file, id, &journal)?;
    Ok(Resumed {
        run: Run {
            id,
            dir,
            config,
            journal: writer,
            _lock: lock,
        },
        program,
        journal,
    })
}

fn check_identity(pinned: &Identity, serves: &Identity) -> Result<(), RunError> {
    if pinned.journal != serves.journal {
        return Err(RunError::Mismatch(format!(
            "the run needs journal format {}; this hd reads format {}",
            pinned.journal, serves.journal
        )));
    }
    if pinned.abi != serves.abi {
        return Err(RunError::Mismatch(format!(
            "the run needs host ABI {}; this hd serves ABI {}",
            pinned.abi, serves.abi
        )));
    }
    if let Some(missing) = pinned
        .providers
        .iter()
        .find(|p| !serves.providers.contains(p))
    {
        return Err(RunError::Mismatch(format!(
            "the run needs the provider `{missing}`, which this hd does not serve"
        )));
    }
    Ok(())
}

/// `run.json`'s text: one JSON object, with the run id and the program's
/// hash (`hd_base::hash128`) as hex.
fn config_json(id: u128, program: &[u8], config: &RunConfig) -> String {
    let limits: serde_json::Map<String, Value> = config
        .grants
        .limits()
        .map(|(key, limit)| {
            let value = match limit {
                Limit::Deny => Value::Bool(false),
                Limit::Entries(entries) => json!(entries),
            };
            (key.to_owned(), value)
        })
        .collect();
    let consent: serde_json::Map<String, Value> = config
        .grants
        .consent
        .entries()
        .map(|(key, consents)| (key.to_owned(), Value::Bool(consents)))
        .collect();
    let value = json!({
        "format": CONFIG_FORMAT,
        "run": id_text(id),
        "journal": config.identity.journal,
        "abi": config.identity.abi,
        "providers": config.identity.providers,
        "program_hash": id_text(hd_base::hash128(program).0),
        "program": config.program,
        "profile": config.profile,
        "grants": { "limits": limits, "consent": consent },
        "time_limit_ms": config.time_limit_ms,
        "args": config.args,
        "cwd": config.cwd.to_string_lossy(),
        "origin_ns": config.origin_ns,
    });
    format!("{value:#}\n")
}

/// The run id, program hash and configuration `run.json` holds.
fn parse_config(text: &[u8]) -> Option<(u128, u128, RunConfig)> {
    let value: Value = serde_json::from_slice(text).ok()?;
    let field = |name: &str| value.get(name);
    let text_of = |name: &str| Some(field(name)?.as_str()?.to_owned());
    let strings = |v: &Value| -> Option<Vec<String>> {
        v.as_array()?
            .iter()
            .map(|s| Some(s.as_str()?.to_owned()))
            .collect()
    };
    if field("format")?.as_u64()? != CONFIG_FORMAT {
        return None;
    }
    let id = parse_id(field("run")?.as_str()?)?;
    let hash = parse_id(field("program_hash")?.as_str()?)?;
    let grants = field("grants")?;
    let limits = grants
        .get("limits")?
        .as_object()?
        .iter()
        .map(|(key, v)| {
            let limit = match v {
                Value::Bool(false) => Limit::Deny,
                v => Limit::Entries(strings(v)?),
            };
            Some((key.clone(), limit))
        })
        .collect::<Option<Vec<_>>>()?;
    let table = grants
        .get("consent")?
        .as_object()?
        .iter()
        .map(|(key, v)| {
            let value = if v.as_bool()? {
                GrantValue::All
            } else {
                GrantValue::Deny
            };
            Some((key.clone(), value))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut granted = Grants::with_limits(limits);
    granted.consent = Consent::new(&table, &[]);
    let config = RunConfig {
        identity: Identity {
            journal: field("journal")?.as_u64()?,
            abi: u32::try_from(field("abi")?.as_u64()?).ok()?,
            providers: strings(field("providers")?)?,
        },
        program: text_of("program")?,
        profile: text_of("profile")?,
        grants: granted,
        time_limit_ms: match field("time_limit_ms")? {
            Value::Null => None,
            v => Some(v.as_u64()?),
        },
        args: strings(field("args")?)?,
        cwd: PathBuf::from(text_of("cwd")?),
        origin_ns: field("origin_ns")?.as_u64()?,
    };
    Some((id, hash, config))
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;

//! The `hd` command. It owns everything outside the core (design-overview
//! §2.2): the file system (`DiskSources`, the disk `CacheStore`), the clock,
//! the executor and the engine (`node::run`,
//! or wasmtime in-process with `--engine wasmtime`; `engine.rs`).
//!
//! It is a library with one entry, [`main`], and one `hd` binary (`main.rs`).
//! Developer builds omit Wasmtime by default; native release builds enable
//! `dist`. The retired `hd-lang` registry crate contains no binary.

mod affected;
mod asked;
mod built;
mod caps;
mod check_cmd;
mod disk;
mod doc_cmd;
mod doc_facts;
mod doc_include;
mod doc_stage;
mod editor;
mod engine;
mod host_text;
mod launcher;
mod linter;
#[cfg(any(unix, windows))]
mod lsp_cmd;
mod native_assets;
#[cfg(feature = "wasmtime")]
mod native_fetch;
mod node;
#[cfg(test)]
mod pipeline_tests;
mod selfhost;
mod stage_jobs;
#[cfg(test)]
mod jobs_tests {
    /// `cli.jobs.default`: the cores less the load, rounded, in 1..=8.
    #[test]
    fn the_default_pool_takes_the_free_cores() {
        let free = |cores, load| super::free_cores(cores, load);
        assert_eq!(free(14, Some(0.0)), 8);
        assert_eq!(free(14, Some(10.4)), 4);
        assert_eq!(free(14, Some(10.5)), 3);
        assert_eq!(free(14, Some(40.0)), 1);
        assert_eq!(free(4, None), 4);
        let load = super::load_average();
        if cfg!(unix) {
            assert!(load.is_some_and(|l| l >= 0.0));
        } else {
            assert_eq!(load, None);
        }
    }
}
#[cfg(any(unix, windows))]
mod process_job;
mod repl;
mod report;
mod snapshot_update;
mod test_cmd;
mod wat;
mod work;

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use hd_cache::DiskStore;
use hd_driver::{BuildProfile, Clock, EngineTarget, Executor, Goal, Host, OptLevel, Output};

use crate::report::Reporter;

/// `cli.exit.hd-failure`: `hd` itself failed, or rejected its command line.
pub(crate) const HD_FAILURE: u8 = 101;

pub(crate) fn fail(message: &str) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::from(HD_FAILURE)
}

/// The end of a command line that names no command: the list of them.
fn usage() -> ExitCode {
    launcher::command(&[])
}

/// Installs the ported stages `HD_SELFHOST` names, as `hd` does before a
/// command that compiles, for a test that calls the driver itself.
///
/// # Errors
/// As the command's: an unknown stage, or one that does not build.
#[cfg(feature = "testing")]
pub fn install_stages() -> Result<(), String> {
    selfhost::install_packages();
    selfhost::install()
}

/// Runs the command on a thread with a pool worker's stack
/// (`hd_sched::pool::WORKER_STACK`), so `hd fmt` and a one-thread build,
/// which run on this thread, take the chains a worker takes
/// (`grammar.limit.chain`). A main thread gets 8 MiB from the OS, and a
/// chain of 10,000 calls needs more. Untouched stack pages cost no memory.
pub fn main() -> ExitCode {
    let work = work::start();
    let trace = work::start_trace();
    let status = match std::thread::Builder::new()
        .name("main".to_owned())
        .stack_size(hd_sched::pool::WORKER_STACK)
        // cost: one thread per `hd` process, whatever the input.
        .spawn(command_main)
    {
        Ok(thread) => thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(_) => command_main(),
    };
    join_publishing();
    selfhost::finish();
    work::finish(work);
    work::finish_trace(trace);
    status
}

/// The threads publishing a build's cache entries while its program
/// runs ([`publish_behind`]).
static PUBLISHING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

/// Publishes `store`'s waiting entries on a thread of their own, so the
/// program runs while they reach the disk (#2629), as cargo's job queue
/// writes a unit's fingerprint beside the next job instead of before it.
/// Diagnostics printed before the build returned, so no entry reaches
/// the store before them; a killed run loses only entries not yet
/// published. Where no thread starts, the store publishes here.
fn publish_behind(store: hd_cache::DeferredStore<work::Store>) {
    if let Ok(thread) = std::thread::Builder::new()
        .name("publish".to_owned())
        // cost: one thread per build that runs a program; it writes the
        // entries this build made, no more.
        .spawn(move || drop(store))
    {
        PUBLISHING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(thread);
    }
}

/// What [`publish_last`] holds.
static LAST: std::sync::Mutex<Vec<hd_cache::DeferredStore<work::Store>>> =
    std::sync::Mutex::new(Vec::new());

/// Publishes `store`'s waiting entries when the program `hd` has printed the
/// report of the build that made them: beside the user's program, before the
/// next build, or at the command's end.
fn publish_last(store: hd_cache::DeferredStore<work::Store>) {
    LAST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(store);
}

/// Publishes what [`publish_last`] holds while the user's program runs.
fn publish_beside() {
    let last = std::mem::take(
        &mut *LAST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    last.into_iter().for_each(publish_behind);
}

/// Publishes what [`publish_last`] holds, and waits for every
/// [`publish_behind`] thread: before the process exits, and before another
/// build reads the store.
fn join_publishing() {
    drop(std::mem::take(
        &mut *LAST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    ));
    let threads = std::mem::take(
        &mut *PUBLISHING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for thread in threads {
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }
}

fn command_main() -> ExitCode {
    let status = dispatch_command();
    let errors = stdlib::errors();
    if errors.is_empty() {
        status
    } else {
        fail(&errors.join("\n"))
    }
}

fn dispatch_command() -> ExitCode {
    #[cfg(any(unix, windows))]
    match std::env::args_os().nth(1).as_deref() {
        Some(arg) if arg == "--process-job" => return process_job::run(),
        Some(arg) if arg == "--launcher" => return launcher::serve(std::env::args_os().skip(2)),
        _ => {}
    }
    selfhost::install_packages();
    let arguments = format_after_command(std::env::args_os().skip(1).collect());
    let Some(command) = arguments.first().and_then(|c| c.to_str()) else {
        // `cli.repl.open.terminal`: `hd` with no arguments on a terminal
        // opens the REPL. `cli.stdin.program`: without a terminal, it runs
        // standard input as a single-file program.
        if !std::io::stdin().is_terminal() {
            return launcher::command(&["--stdin".into()]);
        }
        if let Err(error) = selfhost::install() {
            return fail(&error);
        }
        return repl_command();
    };
    let asks_help = arguments[1..]
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--help");
    if !launcher::IN_RUST.contains(&command) || asks_help {
        return launcher::command(&arguments);
    }
    if compiles(command)
        && let Err(error) = cache_cap().and_then(|_| selfhost::install())
    {
        return fail(&error);
    }
    match (command, &arguments[1..]) {
        ("--version", []) => {
            println!("hd {}", disk::TOOLCHAIN);
            ExitCode::SUCCESS
        }
        ("test", rest) => test_cmd::command(rest),
        ("--repl", rest) => repl_script_command(rest),
        ("doc", rest) => doc_cmd::command(rest),
        #[cfg(any(unix, windows))]
        ("lsp", rest) => lsp_cmd::command(rest),
        ("fix", _) => fail("`fix` is no command of hd; `hd help` lists them"),
        _ => usage(),
    }
}

/// `hd` on a terminal (`cli.repl.open.terminal`): the REPL, which runs on
/// wasmtime only.
#[cfg(feature = "wasmtime")]
fn repl_command() -> ExitCode {
    repl::command()
}

/// `hd` on a terminal, in a build without wasmtime, which the REPL needs.
#[cfg(not(feature = "wasmtime"))]
fn repl_command() -> ExitCode {
    fail(
        "the REPL runs on wasmtime, and this build of hd has none; rebuild with `--features wasmtime`",
    )
}

/// `hd --repl [--engine NAME] FILE` (`cli.repl.script`): a session whose
/// inputs are the lines of FILE, run on the selected engine.
fn repl_script_command(args: &[OsString]) -> ExitCode {
    let mut script: Option<PathBuf> = None;
    let mut flags = Flags::default();
    let mut i = 0;
    while i < args.len() {
        match flags.take(args, &mut i, &[Flag::Engine]) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => return fail(&error),
        }
        if script.is_none() && !args[i].to_string_lossy().starts_with('-') {
            script = Some(PathBuf::from(&args[i]));
            i += 1;
        } else {
            return usage();
        }
    }
    // The REPL's own engine is wasmtime, so it is the default when neither
    // `--engine` nor HD_ENGINE names one (`cli.repl.script.engine`).
    let engine = match flags.engine {
        Some(kind) => kind,
        None if std::env::var_os("HD_ENGINE").is_none_or(|v| v.is_empty()) => {
            engine::EngineKind::Wasmtime
        }
        None => match engine::from_env() {
            Ok(kind) => kind,
            Err(error) => return fail(&error),
        },
    };
    let Some(script) = script else {
        return usage();
    };
    repl::script(&script, engine)
}

/// Whether a command that is still in Rust compiles.
fn compiles(command: &str) -> bool {
    matches!(command, "test" | "doc" | "lsp" | "--repl")
}

/// `--format` is a global flag (`hd help`): written before a command's
/// name, as in `hd --format json test FILE`, it moves after the name,
/// where the command reads it. The program `hd` moves it for its own
/// commands.
fn format_after_command(mut args: Vec<OsString>) -> Vec<OsString> {
    let Some(Ok((_, used))) = report::format_flag(&args, 0) else {
        return args;
    };
    let command = args.get(used).and_then(|c| c.to_str());
    if command.is_some_and(|c| matches!(c, "test" | "doc")) {
        let flag: Vec<OsString> = args.drain(..used).collect();
        args.splice(1..1, flag);
    }
    args
}

pub(crate) struct Wall(pub(crate) Instant);

impl Clock for Wall {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// The cache directory (`cli.cache.directory`): `HD_CACHE`, or the
/// platform's user cache directory followed by `hd`.
pub(crate) fn cache_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("HD_CACHE") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Caches")
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map_or(home, PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME").map_or_else(|| home.join(".cache"), PathBuf::from)
    };
    base.join("hd")
}

/// The compiled-cache directory (`cli.cache.obj`): `obj` in the cache
/// directory.
pub(crate) fn cache_dir() -> PathBuf {
    cache_root().join("obj")
}

/// The compiled entries' size cap (`cli.cache.obj.cap`): `HD_CACHE_MAX_SIZE`
/// as a SIZE, else 10 GiB.
pub(crate) fn cache_cap() -> Result<u64, String> {
    match std::env::var_os("HD_CACHE_MAX_SIZE") {
        None => Ok(hd_cache::disk::DEFAULT_CAP),
        Some(value) => match value.to_str().map(engine::parse_size) {
            Some(Ok(bytes)) => Ok(bytes),
            Some(Err(error)) => Err(format!("HD_CACHE_MAX_SIZE: {error}")),
            None => Err("HD_CACHE_MAX_SIZE is not a valid SIZE".to_owned()),
        },
    }
}

/// The store of the compiled entries under their cap. Dropping it records
/// what it wrote and evicts least recently used packs while over the cap
/// (#2842); a cache it cannot bring under the cap, or of unknown size, is
/// collected by a detached `hd cache gc`, so the command never waits for a
/// walk (`cli.cache.obj.evict`, #1932). Beside other runs it claims what it
/// misses, which the command's `DeferredStore` publishes as it puts it. A
/// command that compiles rejects an invalid cap before it gets here.
/// Opening it is the store's work, not the program's, so it is not
/// counted (`hd_base::work::uncounted`): the run record's name hashes the
/// working directory and the executable's path, whose reading allocates
/// by the place, and two copies of one cache must count the same work.
pub(crate) fn disk_store() -> work::Store {
    work::Store::new(hd_base::work::uncounted(|| {
        open_disk_store()
            .with_claims()
            .with_record(run_record_name())
    }))
}

/// The store of the package stage's answers, which a command opens before
/// its build's. The build's holds the cap for both as the command ends:
/// evicting here would make the build compute what it is about to read. It
/// also warns for both when the cache cannot be written.
pub(crate) fn package_store() -> work::Store {
    work::Store::new(hd_base::work::uncounted(|| {
        set_cache_file_budget();
        DiskStore::new(cache_dir())
            .with_cap(u64::MAX)
            .on_collection_due(spawn_collection)
            .with_claims()
    }))
}

/// The run record's name that `hd --launcher` was given.
pub(crate) static RUN_RECORD: std::sync::OnceLock<hd_base::Hash128> = std::sync::OnceLock::new();

/// The name of this command's run record (`DiskStore::with_record`,
/// #3342): the working directory, the command line and the executable, so
/// each run of one command in one place reads the record the last one
/// left. Another toolchain's run in the same place names the same record
/// and finds none of its keys there; the index answers them.
///
/// `hd --launcher` compiles for a command that runs on Node, and its own
/// command line names a file of that one run, so the command gives it the
/// name ([`RUN_RECORD`]).
pub(crate) fn run_record_name() -> hd_base::Hash128 {
    if let Some(&name) = RUN_RECORD.get() {
        return name;
    }
    let mut h = hd_base::StableHasher::new("run-record");
    let cwd = std::env::current_dir().unwrap_or_default();
    h.str(&cwd.to_string_lossy());
    for arg in std::env::args_os() {
        h.str(&arg.to_string_lossy());
    }
    let exe = std::env::current_exe().unwrap_or_default();
    h.str(&exe.to_string_lossy());
    h.finish()
}

/// The disk store itself, for a consumer that takes a `DiskStore` by value:
/// the wasmtime engine's code cache, which claims nothing. The scale check
/// runs only `check` and `build`, which go through [`disk_store`], so none
/// of its work is counted.
pub(crate) fn open_disk_store() -> DiskStore {
    set_cache_file_budget();
    let store = DiskStore::new(cache_dir())
        .with_cap(cache_cap().unwrap_or(hd_cache::disk::DEFAULT_CAP))
        .on_write_failure(|root, error| warn_cache_write(root, error))
        .on_collection_due(spawn_collection);
    // A path that is no text names no compiler: its builds' entries stay
    // until the cap takes them.
    match std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(Path::to_str)
    {
        Some(path) => store.with_compiler(path, hd_driver::build_identity()),
        None => store,
    }
}

/// Gives the stores of this process a quarter of its open-file limit for
/// the cache's packs and segments, once (`crates/hd_cache/DESIGN.md` §5.4):
/// 64 under macOS's default soft limit of 256, which the REPL's session
/// and completion stores met without a shared budget. The rest is the
/// program's: its sources, its host's files and sockets, and the engine.
/// Cost: one `getrlimit` per process.
fn set_cache_file_budget() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        #[cfg(unix)]
        if let Some(limit) = rustix::process::getrlimit(rustix::process::Resource::Nofile).current {
            let files = usize::try_from(limit / 4).unwrap_or(usize::MAX);
            hd_cache::disk::set_open_file_budget(files);
        }
    });
}

/// Starts `hd cache gc` in the background, with `HD_CACHE_GC=auto`: it
/// collects only when no other process is collecting and the last
/// collection is an interval old. The command does not wait for it, and
/// a failed start leaves the collection to a later command. It writes
/// no work report or trace: their paths belong to the command (#1969).
fn spawn_collection(_root: &std::path::Path) {
    if let Ok(exe) = std::env::current_exe() {
        // cost: one process per collection interval, not waited for.
        let mut command = std::process::Command::new(exe);
        command
            .args(["cache", "gc"])
            .env("HD_CACHE_GC", "auto")
            .env_remove("HD_WORK")
            .env_remove("HD_TRACE")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // cost: the same one process.
        let _ = hd_base::process::synchronized(|| command.spawn());
    }
}

/// Whether this command has warned that the cache cannot be written: this
/// process, or the one that started it as `hd --launcher`.
static CACHE_WARNED: std::sync::Once = std::sync::Once::new();

/// Warns once per command that the compiled cache cannot be written; the
/// command continues uncached (`crates/hd_cache/DESIGN.md` §5.4).
fn warn_cache_write(root: &Path, error: &dyn std::fmt::Display) {
    CACHE_WARNED.call_once(|| {
        warn(format!(
            "warning: cannot write the compiled cache in {}: {error}; continuing without it",
            root.display()
        ));
    });
}

/// Where [`warn`] sends its lines while the REPL's line editor holds the
/// terminal line (`cli.repl.warnings`), or `None` while it does not.
static EDITING: std::sync::Mutex<Option<std::sync::mpsc::Sender<String>>> =
    std::sync::Mutex::new(None);

/// Prints a warning line on standard error. While the REPL edits a line,
/// which Tab's completion may build beside, it goes to the line editor
/// instead ([`route_warnings`]), which prints it above the prompt and draws
/// the line again, never into the line being edited.
pub(crate) fn warn(line: String) {
    let editing = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A sink whose receiver is gone falls back to standard error.
    let line = match editing.as_ref() {
        Some(to) => match to.send(line) {
            Ok(()) => return,
            Err(std::sync::mpsc::SendError(line)) => line,
        },
        None => line,
    };
    drop(editing);
    eprintln!("{line}");
}

/// Sends [`warn`]'s lines to `to` from now on, or with `None` to standard
/// error again. The REPL routes them to its line editor while it reads a
/// line.
#[cfg(any(test, feature = "wasmtime"))]
pub(crate) fn route_warnings(to: Option<std::sync::mpsc::Sender<String>>) {
    *EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = to;
}

/// The `--jobs N` the command line gave (`cli.jobs`); 0 when none did.
static JOBS_FLAG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `--target NAME` (`cli.target.flag.commands`), one per process as
/// `--jobs` is: 0 for none, else 1 plus the target's index in
/// [`hd_driver::WasmTarget::ALL`].
static TARGET_FLAG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The target `--target` named, if the command line has one.
pub(crate) fn target_flag() -> Option<hd_driver::WasmTarget> {
    let at = TARGET_FLAG.load(std::sync::atomic::Ordering::Relaxed);
    hd_driver::WasmTarget::ALL
        .get(usize::from(at).checked_sub(1)?)
        .copied()
}

/// Records `--target`'s target for this process's builds.
pub(crate) fn set_target(target: hd_driver::WasmTarget) {
    let at = hd_driver::WasmTarget::ALL.iter().position(|x| *x == target);
    let at = at.map_or(0, |k| u8::try_from(k + 1).unwrap_or(0));
    TARGET_FLAG.store(at, std::sync::atomic::Ordering::Relaxed);
}

/// The target `--target`'s NAME names (`cli.target.unknown`).
pub(crate) fn parse_target(name: &str) -> Result<hd_driver::WasmTarget, String> {
    hd_driver::WasmTarget::parse(name)
        .ok_or_else(|| format!("`--target {name}`: the Wasm target is wasm32 or wasm64"))
}

/// `--target NAME` or `--target=NAME` at `args[i]`: the target and the
/// words used. Any other NAME is a usage error (`cli.target.unknown`).
fn parse_target_flag(
    args: &[OsString],
    i: usize,
) -> Option<Result<(hd_driver::WasmTarget, usize), String>> {
    let text = args.get(i)?.to_string_lossy();
    let (value, used) = if text == "--target" {
        match args.get(i + 1) {
            Some(v) => (v.to_string_lossy().into_owned(), 2),
            None => return Some(Err("`--target` needs a value: wasm32 or wasm64".to_owned())),
        }
    } else {
        (text.strip_prefix("--target=")?.to_owned(), 1)
    };
    Some(parse_target(&value).map(|t| (t, used)))
}

/// A flag that several commands share, read by [`Flags::take`].
#[derive(Clone, Copy)]
pub(crate) enum Flag {
    Format,
    Package,
    Engine,
    Jobs,
    Cap,
    TimeLimit,
    Target,
}

/// What the shared flags of a command line set. Each is read by one
/// parser, so every command gives the same errors.
#[derive(Default)]
pub(crate) struct Flags {
    /// `--format json` (`cli.json.commands`).
    pub(crate) json: bool,
    /// `-p NAME` (`cli.workspace.select.anywhere`).
    pub(crate) packages: Vec<String>,
    /// `--engine NAME` (`cli.engine.select`).
    pub(crate) engine: Option<engine::EngineKind>,
    /// `--jobs N` (`cli.jobs`), already made the thread count.
    pub(crate) jobs: Option<usize>,
    /// `--cap NAME=VALUE` (`cli.cap.flag.commands`).
    pub(crate) caps: Vec<caps::CapFlag>,
    /// `--time-limit`.
    pub(crate) limits: engine::ProgramLimits,
}

impl Flags {
    /// Reads the flag of `allowed` that `args[*i]` starts, if any, and
    /// moves `i` past its words: whether there was one.
    pub(crate) fn take(
        &mut self,
        args: &[OsString],
        i: &mut usize,
        allowed: &[Flag],
    ) -> Result<bool, String> {
        // Runs `$set` on the value of a flag `$parsed` found, then moves
        // `i` past the flag's words.
        macro_rules! read {
            ($parsed:expr, |$v:pat_param| $set:expr) => {
                if let Some(parsed) = $parsed {
                    let ($v, used) = parsed?;
                    $set;
                    *i += used;
                    return Ok(true);
                }
            };
        }
        let at = *i;
        for flag in allowed {
            match flag {
                Flag::Format => read!(report::format_flag(args, at), |json| self.json = json),
                Flag::Package => read!(disk::package_flag(args, at), |p| self.packages.push(p)),
                Flag::Engine => read!(engine::engine_flag(args, at), |e| self.engine = Some(e)),
                Flag::Jobs => read!(jobs_flag(args, at), |n| {
                    set_jobs(n);
                    self.jobs = Some(n);
                }),
                Flag::Cap => read!(caps::cap_flag(args, at), |cap| self.caps.push(cap)),
                Flag::TimeLimit => read!(engine::time_limit_flag(args, at), |ms| {
                    self.limits.wall_ms = Some(ms);
                }),
                Flag::Target => read!(parse_target_flag(args, at), |t| set_target(t)),
            }
        }
        Ok(false)
    }
}

/// `--jobs N` or `--jobs=N` at `args[i]` (`cli.jobs`): N, at least 1, and the
/// words used. Every command that compiles or tests reads it here, so they
/// all give the same error. [`set_jobs`] makes it the thread count.
pub(crate) fn jobs_flag(args: &[OsString], i: usize) -> Option<Result<(usize, usize), String>> {
    let text = args.get(i)?.to_string_lossy();
    let (value, used) = if text == "--jobs" {
        match args.get(i + 1) {
            Some(v) => (v.to_string_lossy().into_owned(), 2),
            None => return Some(Err("`--jobs` needs a value".to_owned())),
        }
    } else {
        (text.strip_prefix("--jobs=")?.to_owned(), 1)
    };
    Some(match value.parse::<usize>() {
        Ok(n) if n >= 1 => Ok((n, used)),
        _ => Err(format!(
            "`--jobs {value}`: N is a whole number of at least 1"
        )),
    })
}

/// Makes `n` the thread count of this run, over `HD_JOBS` and the cores.
pub(crate) fn set_jobs(n: usize) {
    JOBS_FLAG.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// The thread count (`cli.jobs`, `cli.jobs.env`, `cli.jobs.default`): the
/// flag, else `HD_JOBS`, else the cores other processes leave free.
pub(crate) fn default_jobs() -> usize {
    let flag = JOBS_FLAG.load(std::sync::atomic::Ordering::Relaxed);
    if flag >= 1 {
        return flag;
    }
    std::env::var("HD_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or_else(|| {
            let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
            free_cores(u32::try_from(cores).unwrap_or(u32::MAX), load_average())
        })
}

/// `cli.jobs.default`: the cores less the 1-minute load average, rounded,
/// at least 1 and at most 8, so N concurrent `hd` processes do not each
/// start a pool on every core (#1802 draft 67). With no load average, as
/// on Windows, every core, at most 8.
fn free_cores(cores: u32, load: Option<f64>) -> usize {
    let busy = load.unwrap_or(0.0);
    (0..cores)
        .filter(|&k| f64::from(k) + 0.5 > busy)
        .count()
        .clamp(1, 8)
}

/// The system's 1-minute load average, as `uptime` shows it.
#[cfg(unix)]
#[allow(unsafe_code)]
fn load_average() -> Option<f64> {
    let mut load = [0.0f64; 1];
    // SAFETY: `getloadavg` writes at most `nelem` samples, here 1, into
    // the buffer, which holds 1, and keeps no pointer to it.
    let got = unsafe { libc::getloadavg(load.as_mut_ptr(), 1) };
    (got == 1 && load[0].is_finite()).then_some(load[0])
}

/// No load average off Unix: Windows has none.
#[cfg(not(unix))]
fn load_average() -> Option<f64> {
    None
}

pub(crate) fn executor() -> Executor {
    executor_of(default_jobs())
}

/// The executor of `threads` threads: a pool, or the serial one for 1.
pub(crate) fn executor_of(threads: usize) -> Executor {
    if threads > 1 {
        Executor::Pool(threads)
    } else {
        Executor::Serial(hd_sched::SerialOrder::Priority)
    }
}

/// The build profile `--release` selects (`cli.profile.default`,
/// `cli.profile.release`, `cli.profile.release.hd-file`).
fn profile_of(release: bool) -> BuildProfile {
    if release {
        BuildProfile::Release
    } else {
        BuildProfile::Checked
    }
}

/// Builds `goal` in `profile` over a program's sources and reports its
/// manifest's and the compiler's diagnostics. Warnings are shown; only
/// errors stop the command, which then ends with status 101. `doc_scopes`
/// asks for each module's scope in the output (`hd doc` resolves its links
/// in them). Such a build emits no module that runs, so it keeps the
/// program's default pipeline.
pub(crate) fn build_goal_with(
    program: &disk::Program,
    goal: &Goal,
    profile: BuildProfile,
    doc_scopes: bool,
    rep: &mut Reporter,
) -> Result<Output, ExitCode> {
    let packages = program.packages();
    let pipeline = Pipeline {
        target: packages.target,
        level: packages.level,
        features: packages.features,
    };
    build_goal_in(program, goal, (profile, pipeline), doc_scopes, rep)
}

/// The optimization level `--release` selects (`cli.profile.pipeline.one`).
pub(crate) const fn level_of(release: bool) -> OptLevel {
    if release {
        OptLevel::Optimized
    } else {
        OptLevel::Dev
    }
}

/// The pipeline a build runs (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5): the engine target it is
/// tuned for and the optimization level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pipeline {
    pub(crate) target: EngineTarget,
    pub(crate) level: OptLevel,
    pub(crate) features: Option<hd_driver::HostTargets<hd_driver::WasmFeatures>>,
}

impl Pipeline {
    /// The pipeline of a build that `engine` runs: tuned for its target,
    /// and optimized with `--release` (`cli.profile.pipeline.one`), with
    /// the code generator.
    pub(crate) const fn of(engine: engine::EngineKind, release: bool) -> Self {
        Self {
            target: engine.target(),
            level: level_of(release),
            features: None,
        }
    }

    /// A named engine is final. With no flag the linked host contract
    /// can select a different engine (cli.host.package.native-cli-choice).
    fn for_run(choice: engine::Choice, release: bool) -> Self {
        let targets = choice.targets();
        let features =
            |engine: engine::EngineKind| hd_driver::WasmFeatures::for_target(engine.target());
        Self {
            features: (!choice.named).then(|| hd_driver::HostTargets {
                default: features(targets.default),
                native: features(targets.native),
                external: features(targets.external),
            }),
            ..Self::of(choice.kind, release)
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The pipeline of each build this thread ran, for the tests that
    /// check what each command builds with (`pipeline_tests.rs`).
    static BUILT: std::cell::RefCell<Vec<Pipeline>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Notes the pipeline that built `out`, as the driver reports it.
#[cfg(test)]
pub(crate) fn note_built(out: &Output) {
    BUILT.with_borrow_mut(|built| {
        built.push(Pipeline {
            target: out.target,
            level: out.level,
            features: out.features,
        });
    });
}

#[cfg(not(test))]
pub(crate) const fn note_built(_: &Output) {}

/// The pipelines of the builds this thread ran since the last call.
#[cfg(test)]
pub(crate) fn take_built() -> Vec<Pipeline> {
    BUILT.take()
}

/// [`build_goal_with`], with the pipeline chosen apart from the profile:
/// `hd test --release` builds checked and runs the optimized pipeline
/// (`cli.profile.pipeline.one`), and every build that runs is tuned for
/// the engine that runs it.
pub(crate) fn build_goal_in(
    program: &disk::Program,
    goal: &Goal,
    settings: (BuildProfile, Pipeline),
    doc_scopes: bool,
    rep: &mut Reporter,
) -> Result<Output, ExitCode> {
    // Print, then publish (`crates/hd_cache/DESIGN.md` §5.4): the entries
    // reach the disk when the store drops, after the diagnostics.
    let store = hd_cache::DeferredStore::new(disk_store());
    build_goal_through(program, goal, settings, doc_scopes, rep, &store)
}

/// [`build_goal_in`] through `store`.
fn build_goal_through(
    program: &disk::Program,
    goal: &Goal,
    settings: (BuildProfile, Pipeline),
    doc_scopes: bool,
    rep: &mut Reporter,
    store: &dyn hd_cache::CacheStore,
) -> Result<Output, ExitCode> {
    let (diags, out) = output_of(program, goal, settings, doc_scopes, store);
    rep.diags(&diags);
    out.ok_or_else(|| rep.finish(HD_FAILURE))
}

/// What a build of `goal` reports, its manifest's diagnostics first, and what
/// it gives; none when one of them is an error.
fn output_of(
    program: &disk::Program,
    goal: &Goal,
    settings: (BuildProfile, Pipeline),
    doc_scopes: bool,
    store: &dyn hd_cache::CacheStore,
) -> (Vec<report::Diag>, Option<Output>) {
    let mut diags = program.problems.clone();
    if diags.iter().any(report::Diag::is_error) {
        return (diags, None);
    }
    let out = build_output(program, goal, settings, doc_scopes, store);
    let mut found = report::from_output(&out, program.as_written.as_deref());
    found.extend(caps::required(program, &out));
    report::relocate(&mut found, |f| program.sources.display(f));
    let failed = found.iter().any(report::Diag::is_error);
    diags.extend(found);
    (diags, (!failed).then_some(out))
}

/// The driver's output for `goal` over `program` through `store`,
/// reporting nothing.
fn build_output(
    program: &disk::Program,
    goal: &Goal,
    (profile, pipeline): (BuildProfile, Pipeline),
    doc_scopes: bool,
    store: &dyn hd_cache::CacheStore,
) -> Output {
    let clock = Wall(Instant::now());
    let host = Host {
        std: program.std,
        render_tir: &[],
        sources: &program.sources,
        store,
        clock: &clock,
        executor: executor(),
    };
    let packages = hd_driver::Packages {
        build_profile: profile,
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,

        doc_scopes,
        ..program.packages()
    };
    let out: Output = hd_driver::build_packages(&host, &program.package, &packages, goal);
    note_built(&out);
    out
}

/// The manifest text a stored result's client key holds: a package's,
/// which `caps::required` reads; `None` for a single-file program, which
/// reads none.
pub(crate) fn manifest_text(program: &disk::Program) -> Option<std::sync::Arc<[u8]>> {
    if program.single_file {
        return None;
    }
    hd_project::SourceSet::read(&program.sources, "hd.toml")
}

/// Compiles a program to Wasm bytes, reporting diagnostics.
fn compile(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    rep: &mut Reporter,
) -> Result<Vec<u8>, ExitCode> {
    let store = hd_cache::DeferredStore::new(disk_store());
    let (diags, artifact) = built::artifact(program, settings, &store).map_err(|e| rep.fail(&e))?;
    rep.diags(&diags);
    artifact
        .map(|a| a.wasm)
        .ok_or_else(|| rep.finish(HD_FAILURE))
}

/// The package host contract of a built module, when it declares one
/// with interfaces: one walk over the module's section headers.
pub(crate) fn host_contract(wasm: &[u8]) -> Result<Option<hd_host_abi::schema::Contract>, String> {
    hd_host_abi::schema::from_wasm(wasm)
        .map(|c| c.filter(|c| !c.interfaces.is_empty()))
        .map_err(|e| format!("the built host contract: {e}"))
}

/// The C tables of a built module's C-bound root interfaces
/// (`hd_host_abi::c`), and their import modules: one more walk over its
/// section headers.
pub(crate) fn host_c_tables(
    wasm: &[u8],
) -> Result<
    (
        Vec<hd_host_abi::c::Table>,
        std::collections::BTreeSet<String>,
    ),
    String,
> {
    let tables = hd_host_abi::schema::module_metadata(wasm)
        .map(|m| m.c_tables)
        .map_err(|e| format!("the built host contract: {e}"))?;
    let modules = tables.iter().map(|t| t.module.clone()).collect();
    Ok((tables, modules))
}

/// The message of every command that needs a package and finds none
/// (`cli.run.package-only`).
pub(crate) fn no_package(command: &str) -> String {
    format!(
        "`hd {command}` works on a package, and no `hd.toml` is at or above here; create a package with `hd new`"
    )
}

pub(crate) use hd_stages::node::publish;

#[cfg(all(test, unix))]
#[path = "../tests/support/std_lines.rs"]
mod std_frame_lines;

#[cfg(all(test, unix))]
mod stored_artifact_tests {
    use super::*;
    use hd_testkit::{CountingStore, Scratch};

    /// Waits until every file written so far has a stamp.
    fn settle() {
        std::thread::sleep(disk::SETTLE + std::time::Duration::from_millis(200));
    }

    /// A package `shop` of `n` modules besides `src/main.hd`, whose `main`
    /// panics in `pick`, which `src/f0/mod.hd` declares.
    fn panicking(name: &str, n: usize) -> Scratch {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::write(dir.join("hd.toml"), "[package]\nname = \"shop\"\n").expect("toml");
        std::fs::write(
            dir.join("src/main.hd"),
            include_str!("tests/programs/lib/panicking.hd"),
        )
        .expect("main");
        for i in 0..n {
            let path = dir.join(format!("src/f{i}/mod.hd"));
            std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
            let text = if i == 0 {
                include_str!("tests/programs/lib/panicking_2.hd").to_owned()
            } else {
                include_str!("tests/programs/lib/panicking_module.template.hd")
                    .replace("{{VALUE}}", &i.to_string())
            };
            std::fs::write(path, text).expect("module");
        }
        dir
    }

    /// What the build of `program` gives, its module, and the lookups that
    /// took it.
    fn built_of(
        program: &disk::Program,
        pipeline: Pipeline,
        store: &CountingStore,
    ) -> (Vec<report::Diag>, Vec<u8>, usize) {
        store.reset();
        let settings = (profile_of(false), pipeline);
        let (diags, artifact) = built::artifact(program, settings, store).expect("a build");
        (diags, artifact.expect("built").wasm, store.gets())
    }

    fn compiled(program: &disk::Program, store: &CountingStore) -> (Vec<u8>, usize) {
        let pipeline = Pipeline::of(engine::EngineKind::default(), false);
        let (diags, wasm, gets) = built_of(program, pipeline, store);
        assert_eq!(diags.len(), 0);
        (wasm, gets)
    }

    /// The lines that a panic of `wasm` prints, from the module alone.
    fn panic_lines(wasm: &[u8]) -> Vec<String> {
        let table = hd_run::frames::LineTable::parse(wasm).expect("positions");
        test_cmd::collapse(&table.resolved_lines(&trap_of(wasm)))
            .iter()
            .map(|line| std_frame_lines::normalize_std_lines(line))
            .collect()
    }

    fn load(root: &Path) -> disk::Program {
        let mut program = disk::load_package(root).expect("package");
        program.only_program("main");
        program
    }

    #[test]
    fn host_selection_reports_a_package_warning_once() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../spec/conformance/cli/widening-product-portable-host");
        let mut program = load(&root);
        program.problems.push(
            report::Diag::new(None, hd_diag::Severity::Warning, "provider warning")
                .at("hd.toml", Some(1)),
        );
        let store = CountingStore::default();
        let pipeline = Pipeline::for_run(
            engine::Choice {
                kind: engine::EngineKind::Wasmtime,
                named: false,
            },
            false,
        );
        take_built();
        let (diags, _, _) = built_of(&program, pipeline, &store);
        assert_eq!(take_built(), [pipeline]);
        assert_eq!(diags.len(), 1);
    }

    /// A run of `wasm`'s trap frames.
    fn trap_of(wasm: &[u8]) -> Vec<(u32, u32)> {
        let host = hd_run::HostSetup {
            grants: hd_run::Grants::default(),
            limits: engine::ProgramLimits::default().into(),
            args: Vec::new(),
            program: "main".to_owned(),
        };
        let kind = engine::EngineKind::default();
        let outcome = engine::run(
            kind,
            OptLevel::Dev,
            hd_run::artifact::Image::Wasm(wasm),
            &host,
            (&[], &[]),
            None,
            None,
        )
        .expect("the engine runs");
        assert_eq!(outcome.status(), 3, "{outcome:?}");
        match outcome {
            hd_run::RunEnd::Panic { frames, .. } => frames,
            _ => Vec::new(),
        }
    }

    /// Cost Model (#1510): a warm `hd run` with nothing changed takes the
    /// stored module with one lookup beside the set's stamp table, at 2
    /// modules as at 40, and builds
    /// nothing until a panic asks for its frames, which then print the
    /// lines the cold run's do. A settled edit builds again.
    #[test]
    fn a_warm_run_takes_the_stored_module_and_its_panic_names_its_lines() {
        for n in [1, 40] {
            let dir = panicking(&format!("run-stored-module-{n}"), n);
            settle();
            let store = CountingStore::default();
            let program = load(&dir);
            let (cold, gets) = compiled(&program, &store);
            assert!(gets > n, "{n}: cold, {gets} lookups");
            let (warm, gets) = compiled(&program, &store);
            assert_eq!(gets, 2, "{n}: warm");
            assert_eq!(warm, cold);
            assert_eq!(
                panic_lines(&warm),
                [
                    "<std>/collections/list.hd:LINE std.collections.list.List.index",
                    "src/f0/mod.hd:2 shop.f0.pick",
                    "src/main.hd:4 shop.main.main"
                ],
                "{n}"
            );
            // A comment moves `pick` down a line; the stored module is the
            // same, its frames are the edited file's.
            std::fs::write(
                dir.join("src/f0/mod.hd"),
                include_str!("tests/programs/lib/a_warm_run_takes_the_stored_module_and_its_panic_names_its_lines.hd"),
            )
            .expect("edit");
            settle();
            let program = load(&dir);
            let (_, gets) = compiled(&program, &store);
            assert!(gets > 1, "{n}: an edit builds again");
            let (warm, gets) = compiled(&program, &store);
            assert_eq!(gets, 2, "{n}: warm after the edit");
            assert_eq!(
                panic_lines(&warm),
                [
                    "<std>/collections/list.hd:LINE std.collections.list.List.index",
                    "src/f0/mod.hd:3 shop.f0.pick",
                    "src/main.hd:4 shop.main.main"
                ],
                "{n}"
            );
        }
    }

    /// Cost Model (#1510): a warm `hd FILE` with nothing changed takes the
    /// stored module with one lookup beside its stamp table, as a
    /// package's run does, though the
    /// file reaches std modules; its panic names the cold run's lines,
    /// under the file's stem. A settled edit builds again.
    #[test]
    fn a_warm_single_file_run_takes_the_stored_module_and_its_panic_names_its_lines() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "run-stored-single-file",
        );
        let file = dir.join("pick.hd");
        let text = |comment: &str| {
            include_str!("tests/programs/lib/panicking_single.template.hd")
                .replace("{{COMMENT}}", comment)
        };
        std::fs::write(&file, text("")).expect("file");
        settle();
        let store = CountingStore::default();
        let program = disk::load_file(&file).expect("file");
        let (cold, gets) = compiled(&program, &store);
        assert!(gets > 3, "cold, {gets} lookups");
        let (warm, gets) = compiled(&program, &store);
        assert_eq!(gets, 2, "warm");
        assert_eq!(warm, cold);
        assert_eq!(
            panic_lines(&warm),
            [
                "<std>/collections/list.hd:LINE std.collections.list.List.index",
                "pick.hd:2 pick.pick",
                "pick.hd:5 pick.main"
            ]
        );
        std::fs::write(&file, text("# Picks.\n")).expect("edit");
        settle();
        let program = disk::load_file(&file).expect("file");
        let (_, gets) = compiled(&program, &store);
        assert!(gets > 1, "an edit builds again");
        let (warm, gets) = compiled(&program, &store);
        assert_eq!(gets, 2, "warm after the edit");
        assert_eq!(
            panic_lines(&warm),
            [
                "<std>/collections/list.hd:LINE std.collections.list.List.index",
                "pick.hd:3 pick.pick",
                "pick.hd:6 pick.main"
            ]
        );
    }

    /// Cost Model (#1510): standard input is keyed by its text, which needs
    /// no settling: the same text again takes the stored module with one
    /// lookup, and another text builds its own.
    #[test]
    fn a_warm_stdin_run_is_keyed_by_its_text() {
        let stdin = |n: i32| {
            let text = format!("pub fn main() -> void:\n    let _ = [{n}]\n");
            let found = hd_deps::file_in(&PathBuf::from("/main.hd"), Path::new(""));
            disk::load_text(&text, found.expect("a file")).expect("stdin")
        };
        let store = CountingStore::default();
        let one = stdin(1);
        let (cold, gets) = compiled(&one, &store);
        assert!(gets > 3, "cold, {gets} lookups");
        let again = stdin(1);
        let (warm, gets) = compiled(&again, &store);
        assert_eq!((gets, warm == cold), (1, true), "warm");
        let two = stdin(2);
        let (other, gets) = compiled(&two, &store);
        assert!(gets > 1, "another text builds");
        assert_ne!(other, cold);
    }
}

#[cfg(test)]
mod warning_tests {
    use super::{route_warnings, warn};

    /// `cli.repl.warnings`: a warning another thread raises while the line
    /// editor holds the line, as Tab's completion build does, goes to the
    /// editor, in order, and none does once the line is read.
    #[test]
    fn a_warning_raised_while_a_line_is_edited_goes_to_the_editor() {
        let (to, editor) = std::sync::mpsc::channel();
        route_warnings(Some(to));
        // cost: one thread for this test, as a completion build is one.
        std::thread::scope(|s| {
            s.spawn(|| warn("warning: first".to_owned()));
        });
        warn("warning: second".to_owned());
        route_warnings(None);
        warn("warning: after the read".to_owned());
        let lines: Vec<String> = editor.try_iter().collect();
        let first = lines.iter().position(|l| l == "warning: first");
        let second = lines.iter().position(|l| l == "warning: second");
        assert!(first.is_some() && first < second, "{lines:?}");
        assert!(
            !lines.iter().any(|l| l.ends_with("after the read")),
            "{lines:?}"
        );
    }
}

#[cfg(test)]
mod limit_tests {
    use super::{compiles, format_after_command};
    use std::ffi::OsString;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_command_of_the_program_compiles_nothing_here() {
        for command in ["test", "doc", "lsp", "--repl"] {
            assert!(compiles(command));
        }
        for command in ["check", "run", "main.wasm", "--version", "unknown"] {
            assert!(!compiles(command));
        }
    }

    #[test]
    fn a_leading_format_flag_moves_after_the_command() {
        assert_eq!(
            format_after_command(args(&["--format", "json", "doc", "main.hd"])),
            args(&["doc", "--format", "json", "main.hd"])
        );
        assert_eq!(
            format_after_command(args(&["--format=json", "test"])),
            args(&["test", "--format=json"])
        );
        let file = args(&["--format", "json", "main.hd"]);
        assert_eq!(format_after_command(file.clone()), file);
    }
}

mod stdlib;
pub use stdlib::use_installed_std;

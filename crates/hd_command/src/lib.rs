//! The `hd` command. It owns everything outside the core (design-overview
//! §2.2): the file system (`DiskSources`, the disk `CacheStore`), the clock,
//! the executor and the engine (`node::run`,
//! or hd's own engine in-process with `--engine native`; `engine.rs`).
//!
//! It is a library with one entry, [`main`], and one `hd` binary (`main.rs`).
//! Developer builds omit that engine by default; native release builds enable
//! `dist`. The retired `hd-lang` registry crate contains no binary.

mod asked;
mod disk;
mod engine;
mod launcher;
mod node;
mod selfhost;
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

    #[test]
    fn what_has_ended_keeps_no_core_busy() {
        let others = super::running_others;
        assert_eq!(others("2.17 2.50 1.98 1/169 16045\n"), Some(0.0));
        assert_eq!(others("0.20 0.10 0.05 9/412 7\n"), Some(8.0));
        assert_eq!(others("0.20 0.10 0.05 0/412 7\n"), Some(0.0));
        assert_eq!(others("0.20 0.10"), None);
        assert_eq!(others(""), None);
        let (busy, load) = (super::busy_cores(), super::load_average());
        assert_eq!(busy.is_some(), load.is_some());
    }
}
#[cfg(any(unix, windows))]
mod process_job;
#[cfg(feature = "native")]
mod prompt;
mod repl;
mod test_cmd;
mod test_run;
mod work;

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use hd_cache::packed;
use hd_driver::Clock;

/// `cli.exit.hd-failure`: `hd` itself failed, or rejected its command line.
pub(crate) const HD_FAILURE: u8 = 101;

pub(crate) fn fail(message: &str) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::from(HD_FAILURE)
}

/// Runs the command. On Unix the OS main thread has an 8 MiB stack, while
/// `hd.native` and user programs run on `hd_engine`'s guarded 16 MiB stack and
/// compiling driver jobs run on 32 MiB `WORKER_STACK` threads (`asked::deep`,
/// `launcher::Answer::later`), so spawning an extra main thread is unnecessary
/// and would dirty an extra TLS block and allocator segment. On Windows (where
/// default main-thread stacks are 1 MiB), commands keep the dedicated
/// `WORKER_STACK` thread.
pub fn main() -> ExitCode {
    #[cfg(not(target_os = "linux"))]
    work::return_freed_memory();
    work::allow_huge_pages();
    let work = work::start();
    let trace = work::start_trace();
    #[cfg(feature = "native")]
    engine::stages::keep_own();
    #[cfg(all(feature = "native", unix))]
    hd_host::served::offer(engine::served::image);
    let status = run_main();
    join_publishing();
    selfhost::finish();
    work::finish(work);
    work::finish_trace(trace);
    status
}

#[cfg(not(windows))]
fn run_main() -> ExitCode {
    command_main()
}

#[cfg(windows)]
fn run_main() -> ExitCode {
    match std::thread::Builder::new()
        .name("main".to_owned())
        .stack_size(hd_driver::sched::pool::WORKER_STACK)
        // cost: one thread per `hd` process on Windows, whatever the input.
        .spawn(command_main)
    {
        Ok(thread) => thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(_) => command_main(),
    }
}

/// The threads publishing a build's cache entries while its program
/// runs ([`publish_behind`]).
static PUBLISHING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

/// The stores of builds whose entries wait for the report to be printed
/// ([`publish_last`]).
static LAST: std::sync::Mutex<Vec<packed::Store>> = std::sync::Mutex::new(Vec::new());

/// What is to be kept in the store of the builds ([`keep_later`]).
static LATER: std::sync::Mutex<Vec<Keep>> = std::sync::Mutex::new(Vec::new());

type Keep = Box<dyn FnOnce(&packed::Store) + Send>;

pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Publishes `store`'s waiting entries on a thread of their own, so the
/// program runs while they reach the disk (#2629), as cargo's job queue
/// writes a unit's fingerprint beside the next job instead of before it.
/// Diagnostics printed before the build returned, so no entry reaches
/// the store before them; a killed run loses only entries not yet
/// published. Where no thread starts, the store publishes here.
fn publish_behind(store: packed::Store) {
    behind(move || drop(store));
}

fn behind(publish: impl FnOnce() + Send + 'static) {
    if let Ok(thread) = std::thread::Builder::new()
        .name("publish".to_owned())
        // cost: one thread per build that runs a program; it writes the
        // entries this build made, no more.
        .spawn(publish)
    {
        lock(&PUBLISHING).push(thread);
    }
}

/// Publishes `store`'s waiting entries when the program `hd` has printed the
/// report of the build that made them: beside the user's program, before the
/// next build, or at the command's end.
fn publish_last(store: packed::Store) {
    lock(&LAST).push(store);
}

/// Has `keep` put entries in the command's store once something reads it or it
/// is published, which for a command that runs a program is beside that.
pub(crate) fn keep_later(keep: impl FnOnce(&packed::Store) + Send + 'static) {
    lock(&LATER).push(Box::new(keep));
}

/// The stores of [`publish_last`] with what [`keep_later`] has for them.
struct Waiting {
    stores: Vec<packed::Store>,
    keeps: Vec<Keep>,
}

impl Waiting {
    fn take() -> Waiting {
        Waiting {
            stores: std::mem::take(&mut *lock(&LAST)),
            keeps: std::mem::take(&mut *lock(&LATER)),
        }
    }

    /// The last of the stores, with all that is to be kept, if there is one or
    /// something to keep. Dropping the others publishes them.
    fn store(mut self) -> Option<packed::Store> {
        let last = self.stores.pop();
        if self.keeps.is_empty() {
            return last;
        }
        let store = last.unwrap_or_else(disk_store);
        self.keeps.into_iter().for_each(|keep| keep(&store));
        Some(store)
    }
}

/// The store of the command, which its jobs hand on to each other through
/// [`publish_last`]: each reads what those before it made, before it is
/// published. A command opens the cache once, unless what it made reached the
/// disk beside the user's program ([`publish_beside`]).
fn last_store() -> packed::Store {
    Waiting::take().store().unwrap_or_else(|| {
        // What a job before made, this one reads from the disk.
        join_publishing();
        disk_store()
    })
}

/// Publishes what [`publish_last`] and [`keep_later`] hold while the user's
/// program or its tests run.
fn publish_beside() {
    let waiting = Waiting::take();
    if !(waiting.stores.is_empty() && waiting.keeps.is_empty()) {
        behind(move || drop(waiting.store()));
    }
}

/// Publishes what [`publish_last`] and [`keep_later`] hold, and waits for every
/// [`publish_behind`] thread: before the process exits, and before another
/// build reads the store.
fn join_publishing() {
    drop(Waiting::take().store());
    let threads = std::mem::take(&mut *lock(&PUBLISHING));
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
        #[cfg(feature = "native")]
        Some(arg) if arg == "--stage-images" => {
            let Some(dir) = std::env::args_os().nth(2) else {
                // The list of the commands.
                return launcher::command(&[]);
            };
            return selfhost::ship(Path::new(&dir))
                .map_or_else(|error| fail(&error), |()| ExitCode::SUCCESS);
        }
        #[cfg(feature = "native")]
        Some(arg) if arg == "--serving-image" => {
            let Some(dir) = std::env::args_os().nth(2) else {
                return launcher::command(&[]);
            };
            return selfhost::ship_served(Path::new(&dir))
                .map_or_else(|error| fail(&error), |()| ExitCode::SUCCESS);
        }
        _ => {}
    }
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match &arguments[..] {
        // `cli.repl.open.terminal`: `hd` with no arguments on a terminal
        // opens the REPL. `cli.stdin.program`: without a terminal, it runs
        // standard input as a single-file program.
        [] => {
            let terminal = std::io::stdin().is_terminal();
            let word = if terminal { "--terminal" } else { "--stdin" };
            launcher::command(&[word.into()])
        }
        // The one command that needs no engine.
        [only] if only == "--version" => {
            println!("hd {}", disk::TOOLCHAIN);
            ExitCode::SUCCESS
        }
        _ => launcher::command(&arguments),
    }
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

/// What `HD_CACHE_MAX_SIZE` says of the compiled entries' size cap
/// (`cli.cache.obj.cap`), or nothing. The program `hd` refuses a wrong one, and
/// the cache's reads it (`selfhost/src/cache/size.hd`).
fn cache_cap() -> String {
    let cap = std::env::var_os("HD_CACHE_MAX_SIZE").unwrap_or_default();
    cap.to_string_lossy().into_owned()
}

/// The store of the compiled entries under their cap. Dropping it records
/// what it wrote and evicts least recently used packs while over the cap
/// (#2842); a cache it cannot bring under the cap, or of unknown size, is
/// collected by a detached `hd cache gc`, so the command never waits for a
/// walk (`cli.cache.obj.evict`, #1932). Beside other runs it claims what it
/// misses, which it publishes as it is put. A
/// command that compiles rejects an invalid cap before it gets here.
/// Opening it is the store's work, not the program's, so it is not
/// counted (`hd_base::work::uncounted`): the run record's name hashes the
/// working directory and the executable's path, whose reading allocates
/// by the place, and two copies of one cache must count the same work.
pub(crate) fn disk_store() -> packed::Store {
    hd_base::work::uncounted(|| {
        // A path that is no text names no compiler: its builds' entries stay
        // until the cap takes them.
        let program = std::env::current_exe().ok();
        let program = program.as_deref().and_then(Path::to_str);
        packed::Store::new(packed::Settings {
            root: cache_dir(),
            cap: cache_cap(),
            record: Some(run_record_name()),
            maker: program.map(|path| (path.to_owned(), hd_driver::build_identity())),
            files: open_packs(),
            start: selfhost::start_cache,
            valid: stdlib::inputs_valid,
            warn: |root, why| warn_cache_write(root, &why),
            collect: spawn_collection,
        })
    })
}

/// The name of this command's run record (#3342): the working directory, the command line and the executable, so
/// each run of one command in one place reads the record the last one
/// left. Another toolchain's run in the same place names the same record
/// and finds none of its keys there; the index answers them.
fn run_record_name() -> hd_base::Hash128 {
    let mut h = hd_base::StableHasher::new("run-record");
    let cwd = std::env::current_dir().unwrap_or_default();
    h.str(&cwd.to_string_lossy());
    let mut args = std::env::args_os().peekable();
    let program = args.next().unwrap_or_default();
    h.str(&program.to_string_lossy());
    // `hd --launcher` has a file of its own before the command's words, and two
    // runs of one command share no file.
    if args.peek().is_some_and(|arg| arg == "--launcher") {
        args.by_ref().take_while(|arg| arg != "--").for_each(drop);
    }
    // cost: one word for each of the command line.
    for arg in args {
        h.str(&arg.to_string_lossy());
    }
    let exe = std::env::current_exe().unwrap_or_default();
    h.str(&exe.to_string_lossy());
    h.finish()
}

/// The native code that the native engine compiled, in the same directory.
/// The scale check runs only `check` and `build`, which go through
/// [`disk_store`], so none of its work is counted.
#[cfg(feature = "native")]
pub(crate) fn native_code() -> hd_cache::LooseStore {
    hd_cache::LooseStore::new(cache_dir())
        .on_write_failure(|root, error| warn_cache_write(root, error))
        .on_written(|root| {
            // A stage that does not start collects nothing, as the store that
            // it is of keeps nothing.
            if packed::is_due(root, &cache_cap(), selfhost::start_cache) == Ok(true) {
                spawn_collection(root);
            }
        })
}

/// How many packs of the cache a command holds open: a quarter of its limit
/// of open files (`crates/hd_cache/DESIGN.md` §5.4), 64 under macOS's default
/// soft limit of 256. The rest is the program's: its sources, its host's
/// files and sockets, and the engine. cost: one `getrlimit`.
fn open_packs() -> usize {
    const DEFAULT: usize = 64;
    #[cfg(unix)]
    if let Some(limit) = rustix::process::getrlimit(rustix::process::Resource::Nofile).current {
        return usize::try_from(limit / 4).unwrap_or(usize::MAX).max(1);
    }
    DEFAULT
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
    let editing = lock(&EDITING);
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
#[cfg(any(test, feature = "native"))]
pub(crate) fn route_warnings(to: Option<std::sync::mpsc::Sender<String>>) {
    *lock(&EDITING) = to;
}

/// The `--jobs N` the command line gave (`cli.jobs`); 0 when none did.
static JOBS_FLAG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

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
            // Read once: later this command's own threads run too.
            static BUSY: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
            let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
            let busy = *BUSY.get_or_init(busy_cores);
            free_cores(u32::try_from(cores).unwrap_or(u32::MAX), busy)
        })
}

/// `cli.jobs.default`: the cores less the busy ones, rounded, at least 1 and
/// at most 8, so N concurrent `hd` processes do not each start a pool on every
/// core (#1802 draft 67). Where the system says nothing, as Windows, every core,
/// at most 8.
fn free_cores(cores: u32, busy: Option<f64>) -> usize {
    let busy = busy.unwrap_or(0.0);
    (0..cores)
        .filter(|&k| f64::from(k) + 0.5 > busy)
        .count()
        .clamp(1, 8)
}

/// How many cores other processes keep busy: the 1-minute load average, or on
/// Linux the threads that run or wait for a core now, where those are fewer.
///
/// The average still holds what ended up to some minutes ago, so a command right
/// after another of `hd` took half of the cores of an idle machine. The count
/// alone would leave out a build that waits for a file in this very moment.
///
/// cost: one read of a file that the kernel writes on the spot.
fn busy_cores() -> Option<f64> {
    let load = load_average()?;
    let running = std::fs::read_to_string("/proc/loadavg");
    let others = running.ok().and_then(|line| running_others(&line));
    Some(others.map_or(load, |others| load.min(others)))
}

/// The other running threads that `/proc/loadavg` counts, as `proc(5)` has it:
/// before the slash of its fourth field, with the one that reads it.
fn running_others(line: &str) -> Option<f64> {
    let (running, _) = line.split_whitespace().nth(3)?.split_once('/')?;
    Some(f64::from(running.parse::<u32>().ok()?.saturating_sub(1)))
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

pub(crate) use hd_stages::node::publish;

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

mod stdlib;
pub use selfhost::use_installed_images;
pub use stdlib::use_installed_std;

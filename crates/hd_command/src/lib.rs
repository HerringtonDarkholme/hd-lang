//! The `hd` command. It owns everything outside the core (design-overview
//! §2.2) that the program `hd` does not do itself: it starts that program, and has
//! hd's own engine, in this process, and the JavaScript host for Node (`node.rs`).
//!
//! It is a library with one entry, [`main`], and one `hd` binary (`main.rs`).
//! Developer builds omit that engine by default; native release builds enable
//! `dist`. The retired `hd-lang` registry crate contains no binary.

mod asked;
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
mod prompt;
mod repl;
mod test_cmd;
mod test_run;
mod work;

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The stack of a thread that runs a program or a command.
pub(crate) const WORKER_STACK: usize = 32 << 20;

/// This `hd`'s version.
pub(crate) const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

/// `cli.exit.hd-failure`: `hd` itself failed, or rejected its command line.
pub(crate) const HD_FAILURE: u8 = 101;

pub(crate) fn fail(message: &str) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::from(HD_FAILURE)
}

/// Runs the command. On Unix the OS main thread has an 8 MiB stack, while
/// the program `hd` and user programs run on `hd_engine`'s guarded 16 MiB stack and
/// jobs that wait on [`WORKER_STACK`] threads (`launcher::Answer::later`), so
/// spawning an extra main thread is unnecessary
/// and would dirty an extra TLS block and allocator segment. On Windows (where
/// default main-thread stacks are 1 MiB), commands keep the dedicated
/// `WORKER_STACK` thread.
pub fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if let Some(status) = node::owned::exec() {
        return status;
    }
    #[cfg(unix)]
    hd_host::served::offer(engine::served::opened);
    if hd_run::profiled() {
        hd_host::profiler(launcher::symbols::tell);
    }
    if let Some(status) = engine::in_process::packed() {
        return status;
    }
    #[cfg(not(target_os = "linux"))]
    work::return_freed_memory();
    work::allow_huge_pages();
    let work = work::start();
    let trace = work::start_trace();
    engine::keep_own_stage();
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
        .stack_size(WORKER_STACK)
        // cost: one thread per `hd` process on Windows, whatever the input.
        .spawn(command_main)
    {
        Ok(thread) => thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(_) => command_main(),
    }
}

/// The threads that keep what a command made while it does something else
/// ([`behind`]).
static PUBLISHING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());

pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs `publish` on a thread of its own, which the command's end waits for, or
/// here where no thread starts.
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

/// Waits for every thread of [`behind`], before the process exits.
fn join_publishing() {
    let threads = std::mem::take(&mut *lock(&PUBLISHING));
    for thread in threads {
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    }
}

fn command_main() -> ExitCode {
    #[cfg(any(unix, windows))]
    match std::env::args_os().nth(1).as_deref() {
        Some(arg) if arg == "--process-job" => return process_job::run(),
        Some(arg) if arg == "--stage-images" => {
            let Some(dir) = std::env::args_os().nth(2) else {
                // The list of the commands.
                return launcher::command(&[]);
            };
            return selfhost::ship(Path::new(&dir))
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
            println!("hd {TOOLCHAIN}");
            ExitCode::SUCCESS
        }
        _ => launcher::command(&arguments),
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

/// The native code that the native engine compiled, in the same directory.
pub(crate) fn native_code() -> hd_host::LooseStore {
    hd_host::LooseStore::new(cache_dir())
        .on_write_failure(|root, error| warn_cache_write(root, error))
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

/// Whether this command has warned that the cache cannot be written.
static CACHE_WARNED: std::sync::Once = std::sync::Once::new();

/// Warns once per command that the compiled cache cannot be written; the
/// command continues uncached (`docs/compiler/cache.md` §5.4).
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
pub(crate) fn route_warnings(to: Option<std::sync::mpsc::Sender<String>>) {
    *lock(&EDITING) = to;
}

/// The thread count (`cli.jobs.env`, `cli.jobs.default`): `HD_JOBS`, else the
/// cores other processes leave free. The program `hd` has the flag.
pub(crate) fn default_jobs() -> usize {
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

pub(crate) use hd_program::publish;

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

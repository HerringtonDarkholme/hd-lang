//! Node's processes: the one that runs a program, and the one that runs the
//! cases of `hd test`. The program `hd` writes what each reads, in a directory
//! that has the host's own files from here ([`site`]).
//! The JS host (`host/*.ts`) is embedded as plain JavaScript, stripped of
//! its types at build time (`build.rs`), so the binary is relocatable and
//! no run pays Node's type stripping.

use hd_base::wire::{Reader, Writer};
use hd_run::RunEnd;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(any(all(test, unix), not(feature = "wasmtime")))]
use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(not(feature = "wasmtime"))]
use hd_driver::diagnostics::quote;

use hd_stages::node::{HOST, NODE_ENGINE, NodeChild, no_node, spawn};

/// `node` with the stack of the programs it runs.
pub(crate) fn node_command() -> Command {
    hd_stages::node::command(node_program())
}

/// The library of one C-bound root trait, selected from its declaring
/// package's `native/<target-triple>/` folder (`cli.host.c.file`).
#[derive(Clone, Debug)]
#[cfg_attr(
    not(feature = "wasmtime"),
    expect(dead_code, reason = "only that engine opens a library")
)]
pub struct CLibrary {
    pub module: String,
    pub path: PathBuf,
    /// The `c` of the trait's `[host]` entry.
    pub name: String,
    /// The declaring package, as its manifest names it.
    pub package: String,
    pub triple: String,
}

/// The target triple this `hd` runs on, whose folder holds a C provider.
pub(crate) const TARGET_TRIPLE: &str = env!("HD_TARGET_TRIPLE");

/// `node`: writes the host's files in the directory of a run. The answer is what
/// else the program `hd` tells the host: the program that starts a process in a
/// group of its own, whether signals are handed on in `signals.bin`, and the
/// oldest Node that the host runs on, and the flags of a Node that runs
/// programs.
///
/// cost: one write for each of the host's files.
pub(crate) fn site(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let directory = Path::new(r.str());
    crate::asked::whole(r)?;
    write_host(directory)?;
    let mut out = Writer::default();
    crate::asked::put_text(&mut out, launcher().as_deref());
    out.u8(cfg!(unix).into());
    out.str(NODE_ENGINE);
    crate::asked::put_texts(&mut out, hd_stages::node::flags());
    Ok(out.bytes)
}

fn write_host(directory: &Path) -> Result<(), String> {
    for (name, text) in HOST {
        let path = directory.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Node process groups and Jobs receive the launcher explicitly; the
/// standalone JS host never searches PATH or compiler caches for one.
fn launcher() -> Option<String> {
    if !cfg!(any(unix, windows)) {
        return None;
    }
    let executable = std::env::current_exe().ok()?;
    Some(executable.to_string_lossy().into_owned())
}

/// A directory with the host's files, removed on drop.
pub(crate) struct Scratch(pub(crate) PathBuf);

#[cfg(any(all(test, unix), not(feature = "wasmtime")))]
impl Scratch {
    pub(crate) fn new() -> Result<Self, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hd-run-{}-{n}", std::process::id()));
        let s = Scratch(dir);
        write_host(&s.0)?;
        Ok(s)
    }

    #[cfg(not(feature = "wasmtime"))]
    fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the program `hd`, whose one host trait `root` is the launcher's
/// (`host/launcher.ts`), through its `glue`. `handed` is the file for what the
/// command runs last.
#[cfg(not(feature = "wasmtime"))]
pub(crate) fn run_program(
    wasm: &[u8],
    host: &hd_run::HostSetup,
    root: &hd_host_abi::schema::Interface,
    glue: &str,
    handed: &Path,
) -> Result<RunEnd, String> {
    let dir = Scratch::new()?;
    dir.write("main.wasm", wasm)?;
    dir.write("main.host.mjs", glue.as_bytes())?;
    let hd = std::env::current_exe().map_err(|e| format!("the path of hd: {e}"))?;
    let mut flags = quote(&handed.to_string_lossy());
    if crate::CACHE_WARNED.is_completed() {
        flags.push_str(", \"--cache-warned\"");
    }
    // The command's own words name its run record (`run_record_name`).
    flags.push_str(", \"--\"");
    // cost: one word for each of the command line.
    for word in &host.args {
        flags.push_str(", ");
        flags.push_str(&quote(word));
    }
    let provider = format!(
        "import {{ launcher }} from \"./launcher.js\";\nexport default launcher({}, {}, {}, [{flags}]);\n",
        quote(&hd.to_string_lossy()),
        quote(crate::disk::TOOLCHAIN),
        crate::default_jobs(),
    );
    let path = |name: &str| quote(&dir.0.join(name).to_string_lossy());
    // The host's files that the program `hd` names for the user's program
    // (`selfhost/src/command/node.hd`).
    let signals = if cfg!(unix) {
        format!(
            ",\"signalFile\":{},\"childGroups\":{}",
            path("signals.bin"),
            path("groups.bin")
        )
    } else {
        String::new()
    };
    let config = format!(
        "{{\"program\":{},\"grants\":{{}},\"processLauncher\":{},\"endFile\":{}{signals},\"hostProviders\":[{{\"module\":{},\"grantPath\":{},\"path\":{}}}]}}",
        quote(&host.program),
        quote(&hd.to_string_lossy()),
        path("end.json"),
        quote(&root.module),
        quote(root.selectors.first().map_or("", String::as_str)),
        path("provider.mjs"),
    );
    dir.write("provider.mjs", provider.as_bytes())?;
    dir.write("config.json", config.as_bytes())?;
    Ok(run(dir, &host.args))
}

/// Runs the program in `dir` with `args` in one Node process, with our
/// standard streams, so it reads our input (`ConsoleInput`) and writes as it
/// goes. `config.json` there holds its `Args.program` and its grant.
/// A host that cannot exit after a time-limit panic, because a worker
/// thread is blocked in a system call, kills its own process; the
/// run's status is then in `end.json`, not in the exit status.
pub(crate) fn run(dir: Scratch, args: &[String]) -> RunEnd {
    let end = dir.0.join("end.json");
    #[cfg(unix)]
    let relay = match SignalRelay::new(&dir.0.join("signals.bin")) {
        Ok(relay) => relay,
        Err(error) => return RunEnd::Internal(error),
    };
    #[cfg(unix)]
    let groups = ChildGroups(dir.0.join("groups.bin"));
    let _ = std::io::stdout().flush();
    // cost: one Node process per program run.
    let mut command = node_command();
    command
        .arg(dir.0.join("run.js"))
        .arg(dir.0.join("main.wasm"))
        .arg(dir.0.join("config.json"))
        .args(args);
    // cost: one Node process per program run, O(argv/config bytes) setup.
    let status = spawn(command, true).and_then(|mut child| {
        #[cfg(unix)]
        {
            relay.attach(&child)?;
            relay.wait(&mut child)
        }
        #[cfg(not(unix))]
        {
            child.wait()
        }
    });
    // A blocked worker can force SIGKILL after the supervisor writes
    // the record. A genuine signal without a record follows the relay.
    match std::fs::read(&end) {
        Ok(bytes) => {
            return serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                RunEnd::Internal(format!("invalid Node run end: {error}"))
            });
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return RunEnd::Internal(format!("{}: {error}", end.display()));
        }
        Err(_) => (),
    }
    #[cfg(unix)]
    if let Some(error) = relay.error() {
        return RunEnd::Internal(error);
    }
    match status {
        Ok(s) if s.success() => RunEnd::Exit(0),
        // A signal no `Signals` wait took ended Node by its default
        // action (`signals.ts`), and ends `hd` by the same signal
        // (`cli.cancel.kill`), its scratch files removed first.
        Ok(s) if interrupted(s) => {
            // The status a shell reports for the signal, should its
            // default action not end `hd`.
            #[cfg(unix)]
            let code = relay
                .original(s)
                .map_or(RunEnd::Cancelled.status(), |kind| {
                    u8::try_from(128 + kind.os_number()).unwrap_or(1)
                });
            #[cfg(not(unix))]
            let code = RunEnd::Cancelled.status();
            #[cfg(unix)]
            groups.kill();
            drop(dir);
            #[cfg(unix)]
            relay.end_as_host(s);
            RunEnd::Exit(code)
        }
        Ok(s) => RunEnd::Exit(u8::try_from(s.code().unwrap_or(1).clamp(1, 255)).unwrap_or(1)),
        // Nothing ran: name the engine that is missing, which `hd` may
        // have chosen for a package host trait
        // (`cli.host.package.native-cli-no-node`).
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => RunEnd::Internal(no_node(&e)),
        Err(e) => RunEnd::Internal(format!("node: {e}")),
    }
}

/// The file where `hd run`'s Node host records the process groups of the
/// children it starts (`child-groups.ts`): `hd` kills those still live
/// once a signal has ended the host (`cli.cancel.kill.children`), since
/// the host's default action runs no JavaScript. Each record is a 4-byte
/// little-endian process-group ID, negated once its leader is reaped.
#[cfg(unix)]
struct ChildGroups(PathBuf);

#[cfg(unix)]
impl ChildGroups {
    /// Sends SIGKILL to each recorded group whose leader the host had not
    /// reaped. cost: linear in the records, one read of the file.
    fn kill(&self) {
        let Ok(bytes) = std::fs::read(&self.0) else {
            return;
        };
        for group in live_groups(&bytes) {
            if let Some(group) = rustix::process::Pid::from_raw(group) {
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
        }
    }
}

/// The groups `records` started and did not end: each started group whose
/// negation does not follow it. A torn last record is ignored.
#[cfg(unix)]
fn live_groups(records: &[u8]) -> Vec<i32> {
    let mut live = hd_base::HashSet::default();
    for &record in records.as_chunks::<4>().0 {
        let group = i32::from_le_bytes(record);
        if group > 0 {
            live.insert(group);
        } else {
            live.remove(&group.wrapping_neg());
        }
    }
    live.into_iter().collect()
}

/// SIGUSR2 only announces new bytes; the queue retains each original kind.
#[cfg(unix)]
pub(crate) const FORWARD: nix::sys::signal::Signal = nix::sys::signal::Signal::SIGUSR2;

#[cfg(unix)]
struct SignalRelay {
    state: std::sync::Arc<std::sync::Mutex<SignalRelayState>>,
    _subscriptions: Vec<hd_run::signals::Subscription>,
}
#[cfg(unix)]
struct SignalRelayState {
    pid: Option<nix::unistd::Pid>,
    file: std::fs::File,
    last: Option<hd_run::signals::Kind>,
    error: Option<String>,
}
#[cfg(unix)]
impl SignalRelay {
    fn new(path: &Path) -> Result<Self, String> {
        use std::sync::{Arc, Mutex, PoisonError};
        let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
        let state = Arc::new(Mutex::new(SignalRelayState {
            pid: None,
            file,
            last: None,
            error: None,
        }));
        let target = Arc::clone(&state);
        let subscriptions = hd_run::signals::forward(&hd_run::signals::Kind::ALL, move |kind| {
            let mut state = target.lock().unwrap_or_else(PoisonError::into_inner);
            // cost: append only this notification; the child reads new bytes
            // from its offset, never rescanning the signal history.
            if let Err(error) = state.file.write_all(&[kind as u8]) {
                state.error = Some(format!("signal relay: {error}"));
                if let Some(pid) = state.pid {
                    let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
                }
                return;
            }
            state.last = Some(kind);
            if let Some(pid) = state.pid {
                let _ = nix::sys::signal::kill(pid, FORWARD);
            }
        })?;
        Ok(Self {
            state,
            _subscriptions: subscriptions,
        })
    }
    /// Forwards to `child` from now on, and wakes it for any signal heard
    /// before it started.
    fn attach(&self, child: &std::process::Child) -> std::io::Result<()> {
        let raw = i32::try_from(child.id()).map_err(std::io::Error::other)?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pid = nix::unistd::Pid::from_raw(raw);
        state.pid = Some(pid);
        if state.last.is_some() {
            let _ = nix::sys::signal::kill(pid, FORWARD);
        }
        Ok(())
    }
    /// Waits for the [attached](Self::attach) `child` to end and reaps it.
    fn wait(&self, child: &mut NodeChild) -> std::io::Result<std::process::ExitStatus> {
        use std::sync::PoisonError;
        // Keep the PID waitable until forwarding is disabled. This prevents a
        // late broker callback from signalling a reused PID after reaping.
        let id = rustix::process::Pid::from_child(child);
        loop {
            match rustix::process::waitid(
                rustix::process::WaitId::Pid(id),
                rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT,
            ) {
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => {
                    // A signal interrupted the wait; retry without reaping.
                }
                Err(error) => {
                    self.state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pid = None;
                    return Err(error.into());
                }
            }
        }
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pid = None;
        child.wait()
    }
    fn error(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .error
            .clone()
    }
    /// The portable kind that ended the child: its own signal, or for the
    /// relay's wake, the last kind forwarded.
    fn original(&self, status: std::process::ExitStatus) -> Option<hd_run::signals::Kind> {
        use std::os::unix::process::ExitStatusExt as _;
        status
            .signal()
            .filter(|signal| *signal != FORWARD as i32)
            .and_then(|signal| {
                hd_run::signals::Kind::ALL
                    .into_iter()
                    .find(|kind| kind.os_number() == signal)
            })
            .or_else(|| {
                self.state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .last
            })
    }
    /// A host that an unhandled portable signal ended ends `hd` by the
    /// same kind's default action, as the in-process engine, whose host is
    /// `hd` itself, ends (`cli.cancel.kill`, `cli.cancel.test`). Dropping
    /// the relay first gives the kind back to that default.
    fn end_as_host(self, status: std::process::ExitStatus) {
        if !interrupted(status) {
            return;
        }
        let Some(kind) = self.original(status) else {
            return;
        };
        drop(self);
        if let Ok(signal) = nix::sys::signal::Signal::try_from(kind.os_number()) {
            let _ = nix::sys::signal::raise(signal);
        }
    }
}

/// `hd test`'s Node host hears each signal `hd` hears through the same
/// relay as `hd run`'s (`cli.cancel.test`). Its tests read no terminal, so
/// it keeps its own process group without the foreground: a terminal's
/// Ctrl-C reaches `hd` alone, and the host also listens directly, so a
/// test that signals its own process (`std.process.id`) is heard.
struct TestHost {
    #[cfg(unix)]
    relay: SignalRelay,
}

#[cfg_attr(
    not(unix),
    expect(
        unused_variables,
        clippy::unnecessary_wraps,
        clippy::unused_self,
        reason = "the relay exists on Unix only; elsewhere these keep one signature for both"
    )
)]
impl TestHost {
    fn new(dir: &Path) -> Result<Self, String> {
        Ok(Self {
            #[cfg(unix)]
            relay: SignalRelay::new(&dir.join("signals.bin"))?,
        })
    }
    /// Spawns `command` and attaches the relay to it.
    /// cost: one process per call, which a package's tests make once.
    fn spawn(&self, command: Command) -> Result<NodeChild, String> {
        let child = spawn(command, false).map_err(|e| format!("node: {e}"))?;
        #[cfg(unix)]
        if let Err(error) = self.relay.attach(&child) {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("node: {error}"));
        }
        Ok(child)
    }
    fn wait(&self, child: &mut NodeChild) -> Result<std::process::ExitStatus, String> {
        #[cfg(unix)]
        let status = self.relay.wait(child);
        #[cfg(not(unix))]
        let status = child.wait();
        status.map_err(|e| format!("node: {e}"))
    }
    /// See [`SignalRelay::end_as_host`].
    fn end(self, status: std::process::ExitStatus) {
        #[cfg(unix)]
        self.relay.end_as_host(status);
        #[cfg(not(unix))]
        let _ = status;
    }
}

/// Whether an unhandled portable signal ended the child: its original
/// kind or the relay wake on Unix, and `STATUS_CONTROL_C_EXIT` on Windows.
fn interrupted(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        status.signal().is_some_and(|signal| {
            signal == FORWARD as i32
                || hd_run::signals::Kind::ALL
                    .into_iter()
                    .any(|kind| kind.os_number() == signal)
        })
    }
    #[cfg(windows)]
    {
        status
            .code()
            .is_some_and(|c| c.cast_unsigned() == 0xC000_013A)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = status;
        false
    }
}

/// Ends `hd` as `hd run` does when there is no Node, or one too old:
/// nothing it compiles can go on, and it is no compiler bug to report.
pub(crate) fn exit_unusable(why: &str) {
    let _ = crate::fail(why);
    crate::selfhost::finish();
    std::process::exit(crate::HD_FAILURE.into());
}

/// The Node every host process starts: `node` from PATH. `hd_command`'s own unit
/// tests check its version first, so an older one fails them once.
pub(crate) fn node_program() -> &'static std::ffi::OsStr {
    #[cfg(test)]
    {
        hd_testkit::node::binary()
    }
    #[cfg(not(test))]
    {
        std::ffi::OsStr::new("node")
    }
}

/// What a host that ran test cases did, once it has ended.
pub(crate) struct Closed {
    pub(crate) code: Option<i32>,
    /// The same in words, or the signal that ended it.
    pub(crate) status: String,
    pub(crate) stderr: String,
}

/// Runs the test programs that `batch.json` in the directory `dir` names, in
/// the working directory `cwd`, and hands each line that the host writes to
/// `heard`. One host process has them all, and its workers share each compiled
/// module.
///
/// cost: one Node process, and one step for each line.
pub(crate) fn run_batch(
    dir: &Path,
    cwd: &Path,
    heard: &mut dyn FnMut(&str),
) -> Result<Closed, String> {
    let host = TestHost::new(dir)?;
    // cost: one Node process per hd test command, shared by all programs;
    // compiled module storage is linear in the command's module bytes.
    let mut command = node_command();
    command
        .arg(dir.join("test.js"))
        .arg("--batch")
        .arg(dir.join("batch.json"))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: one Node process for this run/batch, O(argv/config bytes) setup.
    let mut child = host.spawn(command)?;
    let stdout = child.stdout.take().ok_or("node: no standard output")?;
    let stderr = child.stderr.take().ok_or("node: no standard error")?;
    std::thread::scope(|scope| {
        // Drain diagnostics concurrently so a full stderr pipe cannot block
        // the host before it closes stdout.
        // cost: one drain thread per Node process, reading diagnostic bytes once.
        let diagnostics = scope.spawn(move || std::io::read_to_string(stderr));
        let mut unread = None;
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => heard(&line),
                Err(error) => {
                    let _ = child.kill();
                    unread = Some(format!("node: {error}"));
                    break;
                }
            }
        }
        let status = host.wait(&mut child)?;
        host.end(status);
        let stderr = diagnostics
            .join()
            .map_err(|_| "node: diagnostic reader failed".to_owned())?
            .map_err(|error| format!("node: {error}"))?;
        unread.map_or(Ok(()), Err)?;
        Ok(Closed {
            code: status.code(),
            status: status.to_string(),
            stderr,
        })
    })
}

#[cfg(test)]
mod tests {
    /// A group is live from its record to its negation; a reaped group
    /// that a reused ID starts again is live again, and a torn record is
    /// left out.
    #[cfg(unix)]
    #[test]
    fn child_group_records_leave_the_unreaped_groups() {
        let records: Vec<u8> = [7, 9, -7, 11, -11, 7]
            .iter()
            .flat_map(|g: &i32| g.to_le_bytes())
            .chain([1, 2])
            .collect();
        let mut live = super::live_groups(&records);
        hd_base::SliceSort::sort_stable(&mut live[..]);
        assert_eq!(live, [7, 9]);
    }

    #[cfg(unix)]
    #[test]
    fn node_hosts_own_their_process_groups() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
        const GUARD: &str = "HD_NODE_GROUP_TEST_GUARD";
        if std::env::var_os(GUARD).is_some() {
            for mut node in [super::node_command(), hd_testkit::node::command()] {
                let mut child = node
                    .args([
                        "-e",
                        "require('node:fs').readFileSync(0); process.kill(0, 'SIGKILL')",
                    ])
                    .stdin(std::process::Stdio::piped())
                    // cost: one child for each of two fixed constructors.
                    .spawn()?;
                let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id())?);
                let group = nix::unistd::getpgid(Some(pid))?;
                if group != pid {
                    child.kill()?;
                    child.wait()?;
                }
                assert_eq!(group, pid, "Node did not create its own process group");
                drop(child.stdin.take());
                assert_eq!(child.wait()?.signal(), Some(9));
            }
            println!("Node host caller survived");
        } else {
            // The disposable outer group contains a regression too: a
            // broken Node constructor kills this child, never our harness.
            // cost: one disposable test process, running one named test.
            let output = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "node::tests::node_hosts_own_their_process_groups",
                    "--nocapture",
                ])
                .env(GUARD, "1")
                .process_group(0)
                .output()?;
            assert!(
                output.status.success(),
                "a Node host did not preserve its caller: {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8(output.stdout)?.contains("Node host caller survived"));
        }
        Ok(())
    }

    use std::path::Path;

    use super::HOST;
    use hd_base::SliceSort as _;

    /// The program `hd` finds each method of its host trait in the launcher of
    /// a build without Wasmtime, and the launcher has no others.
    #[test]
    fn the_launcher_has_the_methods_of_its_trait() -> Result<(), String> {
        let wasm = crate::selfhost::stages()?.read(hd_stages::Program::Hd)?;
        let contract = hd_host_abi::schema::from_wasm(&wasm)?.unwrap_or_default();
        let root = contract.interfaces.iter().find(|i| !i.handle);
        let mut asked: Vec<&str> = root
            .ok_or("the program `hd` has no host trait")?
            .methods
            .iter()
            .map(|method| method.member.as_str())
            .collect();
        let (_, text) = HOST
            .iter()
            .find(|(name, _)| *name == "launcher.js")
            .ok_or("no launcher is shipped")?;
        let (_, made) = text
            .split_once("export function launcher(")
            .ok_or("the launcher is made by another function")?;
        // The keys of the one object that it returns.
        let mut has: Vec<&str> = made
            .lines()
            .filter_map(|line| line.strip_prefix("    ")?.split_once(": "))
            .map(|(key, _)| key)
            .filter(|key| key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
            .collect();
        asked.sort_stable();
        has.sort_stable();
        assert_eq!(has, asked);
        Ok(())
    }

    /// The embedded host is plain JavaScript (#1697): its entry points are
    /// shipped, and no shipped module names a relative `.ts` module, which
    /// Node would strip on every run.
    #[test]
    fn ships_the_host_as_javascript() {
        let names: Vec<&str> = HOST.iter().map(|(name, _)| *name).collect();
        for entry in ["run.js", "test.js", "node.js", "package.json"] {
            assert!(names.contains(&entry), "{entry} is not shipped: {names:?}");
        }
        for (name, text) in HOST {
            assert!(
                Path::new(name).extension().is_some_and(|e| e == "js") || *name == "package.json",
                "{name} is not JavaScript"
            );
            for quote in ['"', '\''] {
                let suffix = format!(".ts{quote}");
                for (end, _) in text.match_indices(suffix.as_str()) {
                    let start = text[..end].rfind(quote).map_or(0, |i| i + 1);
                    let literal = &text[start..end];
                    assert!(
                        !literal.starts_with("./") && !literal.starts_with("../"),
                        "{name} names {literal}.ts"
                    );
                }
            }
        }
    }
}

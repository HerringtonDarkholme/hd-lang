//! Which engine runs a program: V8 through Node (`node::run`, the
//! developer default), or one in this process, Wasmtime (`hd_run_wasmtime`) or
//! hd's own, `native` (`hd_run_native`), chosen by `--engine NAME` or else
//! `HD_ENGINE`. Those in this process run the default profile's `Console`, `ConsoleInput`, `Clock`, `Args`, `Env`, `FsRead`,
//! `FsWrite`, `Process`, `Random`, `Sys`, `Http`, `Net` and their handle traits; a
//! package host trait selects Node before startup unless `--engine` names
//! an engine in this process, or every one has a C provider, which selects one. `test_run.rs`
//! runs the cases of `hd test`.
//!
//! The wasmtime engine is the `wasmtime` cargo feature, off by default.
//! The `dist` feature enables it for the optimized shipped compiler; developer
//! and test builds with debug assertions keep Node as their default.
//! `in_process.rs` and `wasmtime.rs` have it; a build without the feature
//! has `absent.rs` and `no_wasmtime.rs` in their place, and naming the engine is an error.
//! The feature `native` adds hd's own engine, on x86-64 Linux, where `build.rs`
//! sets `native_engine`.

use std::path::Path;

use hd_driver::{EngineTarget, OptLevel};
use hd_run::journal::End;
use hd_run::{HostSetup, Limits, RunEnd};

#[cfg_attr(not(feature = "wasmtime"), path = "engine/no_wasmtime.rs")]
mod wasmtime;

/// The engines in this process, each a module of the same items.
#[cfg(feature = "wasmtime")]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "engine"]
pub(crate) mod on_wasmtime {
    use hd_run_wasmtime as host;
    const NAME: &str = "wasmtime";
    #[path = "in_process.rs"]
    mod in_process;
    pub(crate) use in_process::*;
}
#[cfg(not(feature = "wasmtime"))]
use absent as on_wasmtime;
#[cfg(native_engine)]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "engine"]
pub(crate) mod on_native {
    use hd_run_native as host;
    const NAME: &str = "native";
    #[path = "in_process.rs"]
    mod in_process;
    pub(crate) use in_process::*;
}
#[cfg(not(native_engine))]
use absent as on_native;
#[cfg(not(native_engine))]
mod absent;

/// A durable run's engine, as the host holds it
/// (`hd_run_wasmtime::Wrapped`).
pub(crate) type DurableEngine = std::sync::Arc<std::sync::Mutex<dyn hd_run::durable::Engine>>;

/// The explicit program limit, which has no default (`cli.limit.none`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgramLimits {
    pub wall_ms: Option<u64>,
}

impl From<ProgramLimits> for Limits {
    fn from(limits: ProgramLimits) -> Self {
        Self {
            fuel: None,
            wall_ms: limits.wall_ms,
        }
    }
}

/// Whole bytes, or a whole number with a binary K/M/G suffix.
pub(crate) fn parse_size(value: &str) -> Result<u64, String> {
    let end = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let (digits, suffix) = value.split_at(end);
    let factor = match suffix {
        "" => Some(1),
        "K" => Some(1024),
        "M" => Some(1024 * 1024),
        "G" => Some(1024 * 1024 * 1024),
        _ => None,
    };
    let number = digits.parse::<u64>().ok();
    number
        .zip(factor)
        .and_then(|(number, factor)| number.checked_mul(factor))
        .ok_or_else(|| {
            format!(
                "`{value}` is not a SIZE; use whole bytes or a whole number followed by K, M or G"
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineKind {
    Node,
    Wasmtime,
    /// hd's own engine, whose machine code QBE makes.
    Native,
}

impl Default for EngineKind {
    fn default() -> Self {
        if cfg!(all(feature = "dist", not(debug_assertions))) {
            Self::Wasmtime
        } else {
            Self::Node
        }
    }
}

impl EngineKind {
    /// The stack a test worker thread needs, when the engine asks for one.
    pub(crate) fn worker_stack(self, level: OptLevel) -> Option<usize> {
        match self {
            Self::Node => None,
            Self::Wasmtime => Some(on_wasmtime::worker_stack(level)),
            Self::Native => Some(on_native::worker_stack(level)),
        }
    }

    /// The target a build that this engine runs is tuned for
    /// (`docs/compiler/optimizer.md` (optimization pipelines) §5). hd's own
    /// engine takes the modules made for Wasmtime: both compile a whole
    /// function ahead of time, with the same Wasm features.
    pub(crate) const fn target(self) -> EngineTarget {
        match self {
            Self::Node => EngineTarget::V8,
            Self::Wasmtime | Self::Native => EngineTarget::Wasmtime,
        }
    }

    /// Its name, as `--engine` takes it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Wasmtime => "wasmtime",
            Self::Native => "native",
        }
    }

    /// The engines that this build has, its default first.
    fn all() -> Vec<EngineKind> {
        let mut all = vec![Self::Node];
        if NO_WASMTIME.is_none() {
            all.push(Self::Wasmtime);
        }
        if cfg!(native_engine) {
            all.push(Self::Native);
        }
        if Self::default() == Self::Wasmtime {
            all.swap(0, 1);
        }
        all
    }

    /// Their names.
    pub(crate) fn offered() -> String {
        let names: Vec<_> = Self::all().into_iter().map(Self::name).collect();
        names.join(" ")
    }

    /// The engine `name`, if this build has it.
    pub(crate) fn named(name: &str) -> Option<EngineKind> {
        Self::all().into_iter().find(|engine| engine.name() == name)
    }
}

/// Runs a built program to its end on `kind`, with the process's standard
/// streams, with the Wasm frames of the trap it ended in, innermost first
/// (empty when it ended any other way). `level` selects wasmtime's engine
/// options. On Node the program and its configuration are in the directory
/// `site`, which the run removes.
///
/// An unhandled Ctrl-C ends `hd` by the signal (`cli.cancel.kill`): on
/// wasmtime at once, the children's groups first (`hd_run::groups`); on
/// Node `hd` passes each signal on to the program's process
/// (`cli.cancel.forward`), which takes it by its own `Signals` wait or
/// ends by it, and then `hd` ends by it too.
pub(crate) fn run(
    kind: EngineKind,
    level: OptLevel,
    image: hd_run::artifact::Image<'_>,
    host: &HostSetup,
    site: Option<crate::node::Scratch>,
    c: &[crate::node::CLibrary],
    sampling: Option<&Path>,
    durable: Option<&DurableEngine>,
) -> Result<RunEnd, String> {
    match kind {
        EngineKind::Node => {
            if durable.is_some() {
                return Err(
                    "a durable run runs on wasmtime or native; add `--engine wasmtime`".into(),
                );
            }
            if sampling.is_some() {
                return Err("guest profiling requires `--engine wasmtime`".into());
            }
            let hd_run::artifact::Image::Wasm(_) = image else {
                return Err("a .cwasm module does not run on Node; build `--format wasm` for a portable module".into());
            };
            let site = site.ok_or("internal: the program has no directory to run in")?;
            Ok(crate::node::run(site, &host.args))
        }
        // Both bind the C providers `c` and refuse any other reachable package
        // trait before guest start.
        EngineKind::Wasmtime => on_wasmtime::run(level, image, host, c, sampling, durable),
        EngineKind::Native => on_native::run(level, image, host, c, sampling, durable),
    }
}

/// Streams of the shared REPL loop. Keep the native stream type when that
/// engine is present, so existing embedders and tests keep their API.
#[cfg(feature = "wasmtime")]
pub(crate) use hd_run_wasmtime::HostIo;

#[cfg(not(feature = "wasmtime"))]
pub(crate) struct HostIo {
    pub(crate) out: Box<dyn std::io::Write + Send>,
    pub(crate) err: Box<dyn std::io::Write + Send>,
    pub(crate) input: Option<Box<dyn std::io::BufRead + Send>>,
}

/// Stops the input that a session runs, if its engine can: a scripted session
/// installs no interrupt handler, on any engine.
pub(crate) type SessionStopper = Option<std::sync::Arc<dyn Fn() + Send + Sync>>;

/// What one run of a session program did (`hd_run_wasmtime::Ran`): the
/// inputs it replayed, skipped (`cli.repl.rebuild.stopped`) and dropped
/// (`cli.repl.rebuild.prefix`), and how the new input ended, when it ran.
pub(crate) struct Ran {
    pub(crate) kept: Vec<u32>,
    pub(crate) skipped: Vec<u32>,
    pub(crate) dropped: Vec<u32>,
    pub(crate) reason: Option<String>,
    pub(crate) live: Option<(RunEnd, End)>,
}

/// A session of the REPL on one engine: it holds the record of its inputs, and
/// replays them.
pub(crate) trait Session {
    fn stopper(&self) -> SessionStopper;

    /// Runs the session program `wasm`: replays the session's inputs from
    /// its journal, each of its text in `sources`, then runs input `live`
    /// when one is asked for (`hd_run_wasmtime::WasmtimeSession::run`).
    fn run(
        &mut self,
        wasm: &[u8],
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String>;

    /// Forget an empty rebuilt prefix without replacing its provider.
    fn clear(&mut self) -> Result<(), String>;

    /// Whether the journal still records, so the session can run another
    /// input.
    fn recording(&self) -> bool;

    fn take_journal_notice(&mut self) -> bool;
}

/// A session on `kind` with the streams `io`, whose directory is `cwd`.
pub(crate) fn session(
    kind: EngineKind,
    io: HostIo,
    cwd: &Path,
) -> Result<Box<dyn Session>, String> {
    match kind {
        EngineKind::Node => Ok(Box::new(NodeSession::new(io, cwd)?)),
        EngineKind::Wasmtime => on_wasmtime::session(io),
        EngineKind::Native => on_native::session(io),
    }
}

/// One persistent Node session. Its protocol carries output and guest
/// reads in order; the real standard input is never the control pipe.
pub(crate) struct NodeSession {
    child: hd_stages::node::NodeChild,
    control: std::process::ChildStdin,
    replies: std::io::BufReader<std::process::ChildStdout>,
    scratch: crate::node::Scratch,
    io: HostIo,
    opened: bool,
    cap: usize,
    has_journal: bool,
    notice: bool,
    /// How long Node may take to exit after `close` before it is killed.
    close_bound: std::time::Duration,
    /// The `try_wait` calls `exited_within` made.
    #[cfg(test)]
    exit_checks: usize,
}

/// A closed session's Node normally exits within milliseconds.
const CLOSE_BOUND: std::time::Duration = std::time::Duration::from_secs(5);

impl NodeSession {
    fn new(io: HostIo, cwd: &std::path::Path) -> Result<Self, String> {
        let scratch = crate::node::Scratch::new()?;
        let mut command = crate::node::node_command();
        // Node exits on its own once the session returns: `process.exit`
        // can deadlock Node v26 in its platform shutdown, a main thread
        // joining a Maglev compile thread that waits for its GC (#2486).
        command
            .args(["--input-type=module", "--eval", "import { pathToFileURL } from 'node:url'; const { driveNodeSession } = await import(pathToFileURL(process.argv[1])); await driveNodeSession();"])
            .arg(scratch.0.join("node.js"))
            .current_dir(cwd);
        // cost: one Node process per session.
        Self::spawn(command, scratch, io)
    }

    /// Starts `command` as the session's Node, its control and reply
    /// streams piped. cost: one process per call, one call per session.
    fn spawn(
        mut command: std::process::Command,
        scratch: crate::node::Scratch,
        io: HostIo,
    ) -> Result<Self, String> {
        use std::process::Stdio;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        // cost: one Node process per persistent session, O(argv/config bytes) setup.
        let mut child = hd_stages::node::spawn(command, false)
            // cost: one Node process per session.
            .map_err(|error| format!("the Node session: {error}"))?;
        let control = child
            .stdin
            .take()
            .ok_or("the Node session has no control stream")?;
        let replies = std::io::BufReader::new(
            child
                .stdout
                .take()
                .ok_or("the Node session has no reply stream")?,
        );
        Ok(Self {
            child,
            control,
            replies,
            scratch,
            io,
            opened: false,
            cap: hd_run::journal::SESSION_CAP,
            has_journal: true,
            notice: false,
            close_bound: CLOSE_BOUND,
            #[cfg(test)]
            exit_checks: 0,
        })
    }

    /// Whether the child exited within `bound` after `close`: a thread
    /// waits for the exit event and this one for its signal, at most
    /// `bound`. cost: one thread per closed session, ended by the exit.
    fn exited_within(&mut self, bound: std::time::Duration) -> bool {
        let (exited, exit) = std::sync::mpsc::channel();
        if on_exit(&self.child, self.replies.get_ref(), exited).is_err()
            || exit.recv_timeout(bound).is_err()
        {
            return false;
        }
        #[cfg(test)]
        {
            self.exit_checks += 1;
        }
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    fn send(&mut self, request: &str) -> Result<(), String> {
        use std::io::Write;
        writeln!(self.control, "{request}")
            .and_then(|()| self.control.flush())
            .map_err(|error| format!("the Node session control stream: {error}"))
    }

    fn receive(&mut self) -> Result<String, String> {
        use std::io::BufRead;
        loop {
            let mut row = String::new();
            if self
                .replies
                .read_line(&mut row)
                .map_err(|error| error.to_string())?
                == 0
            {
                return Err("the Node session ended without a reply".into());
            }
            let row = row.trim_end_matches(['\r', '\n']);
            if let Some(text) = row.strip_prefix("out\t") {
                let text = Self::text(text)?;
                self.io
                    .out
                    .write_all(text.as_bytes())
                    .and_then(|()| self.io.out.flush())
                    .map_err(|error| error.to_string())?;
            } else if let Some(text) = row.strip_prefix("err\t") {
                let text = Self::text(text)?;
                self.io
                    .err
                    .write_all(text.as_bytes())
                    .and_then(|()| self.io.err.flush())
                    .map_err(|error| error.to_string())?;
            } else if let Some(max) = row.strip_prefix("bytes\t") {
                let max: usize = max
                    .parse::<u32>()
                    .map_err(|error| format!("invalid session input size: {error}"))?
                    as usize;
                // BufRead's fill/consume pair shares unread bytes with the
                // text reads, without allocating the guest's requested max.
                let value = match self.io.input.as_mut() {
                    None => "[]".into(),
                    Some(input) => match input.fill_buf() {
                        Ok(bytes) => {
                            let count = max.min(bytes.len());
                            let value = serde_json::to_string(&bytes[..count])
                                .map_err(|error| error.to_string())?;
                            input.consume(count);
                            value
                        }
                        Err(_) => "false".into(),
                    },
                };
                self.send(&format!("{{\"value\":{value}}}"))?;
            } else if matches!(row, "input" | "all") {
                let mut bytes = Vec::new();
                let value = match self.io.input.as_mut() {
                    None if row == "all" => crate::report::quote(""),
                    None => "null".into(),
                    Some(input) if row == "all" => match input.read_to_end(&mut bytes) {
                        Ok(_) => crate::report::quote(&String::from_utf8_lossy(&bytes)),
                        Err(_) => "false".into(),
                    },
                    Some(input) => match input.read_until(b'\n', &mut bytes) {
                        Ok(0) => "null".into(),
                        Ok(_) => {
                            if bytes.last() == Some(&b'\n') {
                                bytes.pop();
                                if bytes.last() == Some(&b'\r') {
                                    bytes.pop();
                                }
                            }
                            crate::report::quote(&String::from_utf8_lossy(&bytes))
                        }
                        Err(_) => "false".into(),
                    },
                };
                self.send(&format!("{{\"value\":{value}}}"))?;
            } else if let Some(error) = row.strip_prefix("error\t") {
                return Err(Self::text(error)?);
            } else {
                return Ok(row.to_owned());
            }
        }
    }

    fn text(json: &str) -> Result<String, String> {
        serde_json::from_str(json).map_err(|_| "the Node session sent an invalid text frame".into())
    }

    fn open(&mut self) -> Result<(), String> {
        if !self.opened {
            self.send(&format!("{{\"op\":\"open\",\"cap\":{}}}", self.cap))?;
            if self.receive()? != "ready" {
                return Err("the Node session did not start".into());
            }
            self.opened = true;
        }
        Ok(())
    }
}

impl Session for NodeSession {
    /// None: an interrupt ends Node and this process together.
    fn stopper(&self) -> SessionStopper {
        None
    }

    fn run(
        &mut self,
        wasm: &[u8],
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String> {
        self.open()?;
        let path = self.scratch.0.join("session.wasm");
        std::fs::write(&path, wasm).map_err(|error| error.to_string())?;
        let pairs: Vec<String> = sources
            .iter()
            .map(|(n, text)| format!("[{n},{}]", crate::report::quote(text)))
            .collect();
        self.send(&format!(
            "{{\"op\":\"run\",\"wasm\":{},\"sources\":[{}],\"live\":{}}}",
            crate::report::quote(&path.to_string_lossy()),
            pairs.join(","),
            live.map_or_else(|| "null".to_owned(), |n| n.to_string()),
        ))?;
        let row = self.receive()?;
        let Some(fields) = row.strip_prefix("ran\t") else {
            return Err("the Node session sent no run outcome".into());
        };
        let fields: Vec<&str> = fields.split('\t').collect();
        let [
            kept,
            skipped,
            dropped,
            reason,
            status,
            end,
            error,
            recording,
            notice,
        ] = fields[..]
        else {
            return Err("the Node session sent an invalid run outcome".into());
        };
        let numbers = |list: &str| -> Result<Vec<u32>, String> {
            list.split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.parse().map_err(|_| "invalid input number".to_owned()))
                .collect()
        };
        let reason = match reason {
            "null" => None,
            text => Some(Self::text(text)?),
        };
        let live = match (status, end) {
            ("-", _) | (_, "-") => None,
            (status, end) => {
                let end = match end {
                    "trapped" => End::Trapped,
                    "stopped" => End::Stopped,
                    "cancelled" => End::Cancelled,
                    "failed" => End::Failed,
                    exit => End::Exit(
                        exit.strip_prefix("exit")
                            .and_then(|s| s.parse().ok())
                            .ok_or("the Node session sent an invalid end")?,
                    ),
                };
                let outcome = match status.parse::<u8>() {
                    Ok(status) => RunEnd::Exit(status),
                    Err(_) => RunEnd::Internal(match error {
                        "null" => "the input failed".to_owned(),
                        text => Self::text(text)?,
                    }),
                };
                Some((outcome, end))
            }
        };
        self.has_journal = recording == "1";
        self.notice = notice == "1";
        Ok(Ran {
            kept: numbers(kept)?,
            skipped: numbers(skipped)?,
            dropped: numbers(dropped)?,
            reason,
            live,
        })
    }
    fn clear(&mut self) -> Result<(), String> {
        self.open()?;
        self.send("{\"op\":\"clear\"}")?;
        if self.receive()? != "cleared" {
            return Err("the Node session did not clear its inputs".into());
        }
        self.has_journal = true;
        Ok(())
    }

    fn recording(&self) -> bool {
        self.has_journal
    }

    fn take_journal_notice(&mut self) -> bool {
        std::mem::take(&mut self.notice)
    }
}

/// Signals `exited` once `child` has exited, from a thread blocked in
/// `waitid`, which leaves the child for its owner to reap.
#[cfg(unix)]
fn on_exit(
    child: &std::process::Child,
    _: &std::process::ChildStdout,
    exited: std::sync::mpsc::Sender<()>,
) -> std::io::Result<()> {
    use rustix::io::Errno;
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let pid = Pid::from_child(child);
    let flags = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
    // cost: one thread per closed session, ended by the exit.
    std::thread::Builder::new()
        .name("hd-node-exit".into())
        .spawn(move || {
            while matches!(waitid(WaitId::Pid(pid), flags), Err(Errno::INTR)) {}
            let _ = exited.send(());
        })?;
    Ok(())
}

/// Signals `exited` once Node's reply stream ends, which its teardown
/// does just before it exits; a Node still running then is killed.
#[cfg(windows)]
fn on_exit(
    _: &std::process::Child,
    replies: &std::process::ChildStdout,
    exited: std::sync::mpsc::Sender<()>,
) -> std::io::Result<()> {
    use std::os::windows::io::AsHandle;
    let mut stream = std::fs::File::from(replies.as_handle().try_clone_to_owned()?);
    // cost: one thread per closed session, ended by the stream's end.
    std::thread::Builder::new()
        .name("hd-node-exit".into())
        .spawn(move || {
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
            let _ = exited.send(());
        })?;
    Ok(())
}

impl Drop for NodeSession {
    /// Closes the session. Nothing reads Node's status after `close`, so a
    /// Node that has not exited within the bound is killed.
    fn drop(&mut self) {
        if self.send("{\"op\":\"close\"}").is_err() || !self.exited_within(self.close_bound) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// The key of a release image, with epoch checks when `epochs`
/// (`hd_run_wasmtime::EngineConfig::epochs`).
pub(crate) fn native_key(kind: EngineKind, epochs: bool) -> Result<hd_base::Hash128, String> {
    match kind {
        EngineKind::Node => Err(NO_IMAGE.into()),
        EngineKind::Wasmtime => on_wasmtime::native_key(epochs),
        EngineKind::Native => on_native::native_key(epochs),
    }
}

/// ruled out: `cli.native.engine`, which the program `hd` keeps.
const NO_IMAGE: &str = "internal: an image for Node";

/// Whether ported stages run in a Node process: this build has no
/// Wasmtime. Their images are then their Wasm modules.
pub(crate) const STAGES_ON_NODE: bool = NO_WASMTIME.is_some();

/// Why this build runs nothing on Wasmtime, if so.
pub(crate) const NO_WASMTIME: Option<&str> = wasmtime::UNAVAILABLE;

/// The runner of the ported stages' programs. The Node host's modules go
/// where images go, and `unusable` hears why there is no Node to run
/// them on, or no image of one.
pub(crate) fn stage_runner(
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
) -> Result<std::sync::Arc<dyn hd_driver::selfhost::StageRunner>, String> {
    if STAGES_ON_NODE {
        let mut files = Vec::new();
        for (program, image) in &images {
            files.push((*program, image.file()?));
        }
        let stages: Vec<_> = files.iter().map(|(p, file)| (*p, &**file)).collect();
        let host = crate::selfhost::keep(hd_stages::node::keep_host)?;
        return Ok(std::sync::Arc::new(hd_stages::node::NodeStages::new(
            &stages,
            &host,
            crate::node::node_program(),
            unusable,
        )));
    }
    Ok(wasmtime::stage_runner(images, unusable))
}

/// The key of what makes a stage's image from its Wasm.
pub(crate) fn stage_image_key() -> Result<hd_base::Hash128, String> {
    if STAGES_ON_NODE {
        return Ok(hd_base::hash128(b"stage-wasm-v1"));
    }
    wasmtime::stage_key(hd_base::work::on())
}

/// The image of a stage's module, of key `key`: under `HD_WORK`, one whose
/// code counts the instructions it runs. cost: one native compile,
/// or on Node one copy.
pub(crate) fn stage_image(wasm: &[u8], key: hd_base::Hash128) -> Result<Vec<u8>, String> {
    if STAGES_ON_NODE {
        return Ok(wasm.to_vec());
    }
    wasmtime::precompile_stage(wasm, hd_base::work::on()).and_then(|native| {
        hd_run::artifact::encode(native, wasm, key, hd_run::artifact::Maker::Wasmtime)
    })
}

/// The image of the program `hd`, of key `key`, which the ordinary runner
/// maps ([`stage_image`] is a stage's).
#[cfg(feature = "wasmtime")]
pub(crate) fn program_image(wasm: &[u8], key: hd_base::Hash128) -> Result<Vec<u8>, String> {
    wasmtime::precompile_stage(wasm, false).and_then(|native| {
        hd_run::artifact::encode(native, wasm, key, hd_run::artifact::Maker::Wasmtime)
    })
}

/// The key of the native compiler that makes [`program_image`].
#[cfg(feature = "wasmtime")]
pub(crate) fn program_key() -> Result<hd_base::Hash128, String> {
    wasmtime::stage_key(false)
}

/// Whether `path`, which its key names, is the whole image of `key`. A
/// module has no key inside: it is written elsewhere and renamed, so one
/// that is there is whole.
pub(crate) fn has_stage_image(path: &Path, key: hd_base::Hash128) -> bool {
    if STAGES_ON_NODE {
        return path.is_file();
    }
    hd_run::artifact::Native::open(path).is_ok_and(|image| image.key == key)
}

/// A release image for `kind`, with epoch checks when `epochs`, reusing the
/// machine code of the last build of `out`.
pub(crate) fn precompile_reusing(
    kind: EngineKind,
    wasm: &[u8],
    out: &Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    match kind {
        EngineKind::Node => Err(NO_IMAGE.into()),
        EngineKind::Wasmtime => on_wasmtime::precompile_reusing(wasm, out, epochs),
        EngineKind::Native => on_native::precompile_reusing(wasm, out, epochs),
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineKind, ProgramLimits, parse_size};
    use hd_run::Limits;

    /// A session's Node that never exits after `close` is killed once the
    /// close bound passes, so dropping the session returns (#2486).
    #[test]
    fn a_session_node_that_never_exits_after_close_is_killed() {
        use std::time::{Duration, Instant};
        let scratch = crate::node::Scratch::new().unwrap();
        let mut command = crate::node::node_command();
        command.args([
            "--eval",
            "process.stdout.write('ready\\n'); setInterval(() => {}, 1000);",
            "--",
        ]);
        let io = super::HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(std::io::sink()),
            input: None,
        };
        // cost: one Node process for this test.
        let mut session = super::NodeSession::spawn(command, scratch, io).unwrap();
        // Prove the fake host is running. Slow Node startup must not mask an
        // immediate CLI-option error and falsely satisfy the close bound.
        let mut ready = String::new();
        std::io::BufRead::read_line(&mut session.replies, &mut ready).unwrap();
        assert_eq!(ready, "ready\n");
        session.close_bound = Duration::from_millis(100);
        let start = Instant::now();
        // The drop returns only once its wait sees the child end.
        drop(session);
        let took = start.elapsed();
        assert!(
            took >= Duration::from_millis(100) && took < super::CLOSE_BOUND,
            "{took:?}"
        );
    }

    /// A session's process that exits after `close` ends the drop at its
    /// exit: the close waits for the exit event and checks the status once.
    #[cfg(unix)]
    #[test]
    fn a_session_close_waits_for_the_exit_once() {
        use std::time::{Duration, Instant};
        let scratch = crate::node::Scratch::new().unwrap();
        // cost: one shell process for this test.
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "head -n 1 > /dev/null; sleep 0.3"]);
        let io = super::HostIo {
            out: Box::new(std::io::sink()),
            err: Box::new(std::io::sink()),
            input: None,
        };
        // cost: one shell process for this test.
        let mut session = super::NodeSession::spawn(command, scratch, io).unwrap();
        session.send("{\"op\":\"close\"}").unwrap();
        let start = Instant::now();
        assert!(session.exited_within(super::CLOSE_BOUND));
        let took = start.elapsed();
        assert!(
            took >= Duration::from_millis(300) && took < super::CLOSE_BOUND,
            "{took:?}"
        );
        assert_eq!(session.exit_checks, 1);
    }

    #[cfg(all(feature = "dist", not(debug_assertions)))]
    #[test]
    fn shipped_build_defaults_to_wasmtime() {
        assert_eq!(EngineKind::default(), EngineKind::Wasmtime);
        assert!(super::wasmtime::UNAVAILABLE.is_none());
    }

    #[cfg(not(all(feature = "dist", not(debug_assertions))))]
    #[test]
    fn developer_and_test_builds_default_to_node() {
        assert_eq!(EngineKind::default(), EngineKind::Node);
    }

    #[test]
    fn sizes_use_exact_binary_units_and_allow_zero() {
        for (input, expected) in [
            ("0", 0),
            ("0G", 0),
            ("0001K", 1024),
            ("65536", 65_536),
            ("256M", 256 * 1024 * 1024),
            ("2G", 2 * 1024 * 1024 * 1024),
            ("18446744073709551615", u64::MAX),
            ("18014398509481983K", u64::MAX - 1023),
        ] {
            assert_eq!(parse_size(input), Ok(expected), "{input}");
        }
    }

    #[test]
    fn sizes_reject_non_forms_and_overflow() {
        for input in [
            "",
            "K",
            "+1",
            "-1",
            " 1",
            "1 ",
            "1 K",
            "1.0",
            "1k",
            "1m",
            "1g",
            "1KB",
            "1KiB",
            "1T",
            "1ms",
            "１",
            "١",
            "18446744073709551616",
            "18014398509481984K",
            "17592186044416M",
            "17179869184G",
        ] {
            assert!(parse_size(input).is_err(), "accepted {input:?}");
        }
    }

    #[test]
    fn program_limits_preserve_omission_zero_and_explicit_values() {
        for wall_ms in [None, Some(0), Some(500)] {
            assert_eq!(
                Limits::from(ProgramLimits { wall_ms }),
                Limits {
                    fuel: None,
                    wall_ms,
                }
            );
        }
    }
}

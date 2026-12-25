//! Runs the ported stages in a Node process, for an `hd` without Wasmtime
//! (`hd_driver::selfhost::StageRunner`). `host/stage-node.ts` is the other
//! side, and says what the frames are.
//!
//! The process starts when the first job does, so a run with nothing to
//! parse starts none. It takes one instance at a time and stays for the
//! next: the syntax stage's calls wait for each other on one process,
//! since V8 parses a file faster than a process starts, and each front
//! instance that lives beside another has a process of its own.
//!
//! No process outlives this one: it ends when its standard input does,
//! and `node_job` ends it while a stage computes. Only one side writes at
//! a time, so no full pipe can stop both.
//!
//! cost: one Node per instance alive at once; per call one write of the
//! input, and one read and one copy of each column.

use std::ffi::OsStr;
use std::io::{self, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::{Front, Given, Program, StageRunner};
use hd_syntax::columns::{Columns, Syntax};

use super::{HOST, NODE_ENGINE, NodeChild, OLD_NODE, command, no_node, publish};
use crate::columns::{copied, take};

/// The host's modules that the process loads.
const MODULES: [&str; 4] = [
    "package.json",
    "node-lifetime.js",
    "stage.js",
    "stage-node.js",
];

/// Frames to the process.
const RUN: u8 = 1;
const DATA: u8 = 2;

/// A frame from the process.
enum Frame {
    /// A column: its tag, the bytes per element, and the elements.
    Column(u32, u8, Vec<u8>),
    Ask(Vec<u8>),
    Done,
    Failed(String),
}

/// The stages' modules, and the processes that wait for a job.
pub struct NodeStages {
    /// What to do when there is no Node to use; a test goes on.
    unusable: fn(&str),
    /// The program that starts Node.
    node: &'static OsStr,
    modules: Vec<(Program, PathBuf)>,
    /// Where the host's modules are written, once.
    host: PathBuf,
    idle: Arc<Mutex<Vec<Process>>>,
    /// Held during a syntax call.
    parsing: Mutex<()>,
}

impl NodeStages {
    /// Runs the module at each path; the host's modules go under `dir`.
    #[must_use]
    pub fn new(
        modules: &[(Program, &Path)],
        dir: &Path,
        node: &'static OsStr,
        unusable: fn(&str),
    ) -> NodeStages {
        NodeStages {
            unusable,
            node,
            modules: modules.iter().map(|(p, m)| (*p, m.to_path_buf())).collect(),
            host: host_dir(dir),
            idle: Arc::default(),
            parsing: Mutex::new(()),
        }
    }

    /// A process that has begun an instance of `program`.
    fn begin(&self, program: Program) -> Result<Process, String> {
        let name = program.name();
        let module = self
            .modules
            .iter()
            .find(|(p, _)| *p == program)
            .and_then(|(_, module)| module.to_str())
            .ok_or_else(|| format!("no `{name}` stage is loaded"))?;
        let idle = lock(&self.idle).pop();
        let mut process = match idle {
            Some(process) => process,
            None => {
                Process::start(&self.host, self.node, self.unusable).map_err(|e| of(name, &e))?
            }
        };
        process
            .send(RUN, module.as_bytes())
            .map_err(|e| of(name, &e))?;
        Ok(process)
    }

    /// One instance of `program` on `source`: its columns, put in `given`.
    /// cost: the stage's work, and one pipe write and read of the source and
    /// of each column.
    fn once(&self, program: Program, source: &[u8], given: Given) -> Result<Given, String> {
        let name = program.name();
        let mut process = self.begin(program)?;
        process.send(DATA, source).map_err(|e| of(name, &e))?;
        copied(source.len());
        let mut given = Ok(given);
        let ended = loop {
            match process.receive().map_err(|e| of(name, &e))? {
                Frame::Column(tag, width, bytes) => take(&mut given, tag, width, &bytes),
                Frame::Ask(_) => return Err(of(name, "it asks for something")),
                Frame::Done => break Ok(()),
                Frame::Failed(why) => break Err(of(name, &why)),
            }
        };
        lock(&self.idle).push(process);
        ended.and(given)
    }

    /// The columns of the syntax stage alone for `source`, or `None` when
    /// it gives none, or why it failed or they do not make a syntax. Each
    /// call is a fresh instance.
    ///
    /// # Errors
    /// The stage failed, or its columns do not make a syntax.
    pub fn syntax(&self, source: &str) -> Result<Option<Syntax>, String> {
        let _one = lock(&self.parsing);
        let columns = Given::Syntax(Box::new(Columns::new(source.as_bytes())));
        match self.once(Program::Syntax, source.as_bytes(), columns)? {
            Given::Syntax(columns) => columns.finish().map_err(|e| e.0),
            Given::Unit(_) => unreachable!("ruled out: the call began with a file's columns"),
        }
    }

    /// `program`'s answer to `request`: its one column, the first.
    fn answer(&self, program: Program, request: &[u8]) -> Result<Vec<u8>, String> {
        let none = Given::Unit(Box::default());
        let Given::Unit(columns) = self.once(program, request, none)? else {
            unreachable!("ruled out: the call began with a unit's columns");
        };
        let [answer, rest @ ..] = *columns;
        if rest.iter().any(Option::is_some) {
            return Err(of(
                program.name(),
                "it gave a column that is not its answer",
            ));
        }
        answer.ok_or_else(|| of(program.name(), "it gave no answer"))
    }

    /// Starts an instance of `program` that takes jobs.
    fn jobs(&self, program: Program) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(Running {
            name: program.name(),
            live: Some(self.begin(program)?),
            asked: false,
            failed: String::new(),
            idle: Arc::clone(&self.idle),
        }))
    }

    /// The same, with `settings` as the first job, which gives nothing.
    fn jobs_with(&self, program: Program, settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let mut running = self.jobs(program)?;
        let none = Given::Unit(Box::default());
        running.run(settings, none, &mut |_| Vec::new())?;
        Ok(running)
    }
}

impl StageRunner for NodeStages {
    fn code(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        self.answer(Program::Code, request)
    }

    fn front(&self) -> Result<Box<dyn Front>, String> {
        self.jobs(Program::Front)
    }

    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        self.jobs_with(Program::Opt, settings)
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        self.jobs(program)
    }
}

/// An instance that takes jobs: between them it waits for the answer to
/// its request `next`. An empty answer ends it.
struct Running {
    name: &'static str,
    live: Option<Process>,
    /// Whether it waits for the answer to `next`.
    asked: bool,
    /// Why there is no instance: what ended it.
    failed: String,
    idle: Arc<Mutex<Vec<Process>>>,
}

impl Running {
    /// Runs `job`, whose columns go into `given`.
    fn job(
        &mut self,
        process: &mut Process,
        job: &[u8],
        given: &mut Result<Given, String>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<(), String> {
        let mut answer = Some(job.to_vec());
        loop {
            match process.receive_unless(self.asked)? {
                Some(Frame::Column(tag, width, bytes)) => take(given, tag, width, &bytes),
                Some(Frame::Ask(request)) if request != b"next" => {
                    copied(request.len());
                    let answer = serve(&request);
                    process.send(DATA, &answer)?;
                    copied(answer.len());
                }
                None | Some(Frame::Ask(_)) => {
                    self.asked = true;
                    let Some(job) = answer.take() else {
                        return Ok(());
                    };
                    process.send(DATA, &job)?;
                    copied(job.len());
                    self.asked = false;
                }
                Some(Frame::Done) => return Err("it ended before its jobs did".to_owned()),
                Some(Frame::Failed(why)) => return Err(why),
            }
        }
    }

    /// Ends the instance, and keeps its process for the next one.
    fn end(&mut self, process: &mut Process) -> Result<(), String> {
        if !std::mem::take(&mut self.asked) {
            match process.receive()? {
                Frame::Ask(request) if request == b"next" => {}
                _ => return Err("it gave something with no job".to_owned()),
            }
        }
        process.send(DATA, &[])?;
        match process.receive()? {
            Frame::Done => Ok(()),
            Frame::Failed(why) => Err(why),
            _ => Err("it gave something after its last job".to_owned()),
        }
    }
}

impl Front for Running {
    /// cost: the stage's work, and one pipe write and read of the job, of
    /// each request and answer, and of each column.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let Some(mut process) = self.live.take() else {
            return Err(self.failed.clone());
        };
        let mut given = Ok(given);
        if let Err(why) = self.job(&mut process, &job, &mut given, serve) {
            // The process goes with the instance: dropping it kills it.
            self.failed = of(self.name, &why);
            return Err(self.failed.clone());
        }
        self.live = Some(process);
        given
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The stage reported nothing after its last job, so there is no
        // run left to give an error to.
        if let Some(mut process) = self.live.take()
            && self.end(&mut process).is_ok()
        {
            lock(&self.idle).push(process);
        }
    }
}

/// A failure of stage `name`.
fn of(name: &str, why: &str) -> String {
    format!("the `{name}` stage on Node: {why}")
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A Node process. Dropping it kills it.
struct Process {
    child: NodeChild,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    unusable: fn(&str),
}

impl Process {
    fn start(host: &Path, node: &OsStr, unusable: fn(&str)) -> Result<Process, String> {
        write_host(host)?;
        let mut command = command(node);
        command
            .arg(host.join("stage-node.js"))
            .arg(NODE_ENGINE)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // What Node says when it dies is for the user to see.
            .stderr(Stdio::inherit());
        // cost: one per instance alive at once; an idle one is taken first.
        let mut child = spawn(command).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => {
                let why = no_node(&e);
                unusable(&why);
                why
            }
            _ => format!("node: {e}"),
        })?;
        let to = child.stdin.take().ok_or("node: no standard input")?;
        let from = child.stdout.take().ok_or("node: no standard output")?;
        Ok(Process {
            child,
            to,
            from: BufReader::with_capacity(1 << 16, from),
            unusable,
        })
    }

    fn send(&mut self, kind: u8, payload: &[u8]) -> Result<(), String> {
        let sent = u32::try_from(payload.len())
            .map_err(io::Error::other)
            .and_then(|len| {
                let mut head = [kind; 5];
                head[1..].copy_from_slice(&len.to_le_bytes());
                self.to.write_all(&head)?;
                self.to.write_all(payload)
            });
        sent.map_err(|e| self.ended(&e))
    }

    /// Nothing when the process already waits for an answer.
    fn receive_unless(&mut self, waits: bool) -> Result<Option<Frame>, String> {
        if waits {
            return Ok(None);
        }
        self.receive().map(Some)
    }

    fn receive(&mut self) -> Result<Frame, String> {
        self.frame().map_err(|e| self.ended(&e))
    }

    fn frame(&mut self) -> io::Result<Frame> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        let [kind, len @ ..] = self.array::<5>()?;
        let len = u32::from_le_bytes(len);
        match kind {
            1 => {}
            2 => return Ok(Frame::Ask(self.bytes(len)?)),
            3 => return Ok(Frame::Done),
            4 => {
                let why = self.bytes(len)?;
                return Ok(Frame::Failed(String::from_utf8_lossy(&why).into_owned()));
            }
            // Before its payload, whose length may be anything.
            _ => return Err(bad(format!("it sent a frame of kind {kind}"))),
        }
        let len = len
            .checked_sub(5)
            .ok_or_else(|| bad("it sent a column with no tag".to_owned()))?;
        let [tag @ .., width] = self.array::<5>()?;
        Ok(Frame::Column(
            u32::from_le_bytes(tag),
            width,
            self.bytes(len)?,
        ))
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.from.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    /// The next `len` bytes. A length the process made up allocates only
    /// what follows it.
    fn bytes(&mut self, len: u32) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity((len as usize).min(1 << 20));
        (&mut self.from)
            .take(u64::from(len))
            .read_to_end(&mut bytes)?;
        if bytes.len() == len as usize {
            Ok(bytes)
        } else {
            Err(io::ErrorKind::UnexpectedEof.into())
        }
    }

    /// Why a read or write failed: how the process ended, or what it sent
    /// that is no frame. Its end is waited for [`ENDS_WITHIN`] at most.
    fn ended(&mut self, error: &io::Error) -> String {
        if error.kind() == io::ErrorKind::InvalidData {
            let _ = self.child.kill();
            return format!("{error}, which `hd` does not know");
        }
        // A failed pipe means the process is ending, and its status says
        // why. cost: a failure's path only, at most 100 waits.
        for _ in 0..100 {
            match self.child.try_wait() {
                Ok(Some(status)) if status.code() == Some(OLD_NODE) => {
                    let why = format!(
                        "the Node engine cannot start: `node` on PATH is too old; install Node.js {NODE_ENGINE} or later"
                    );
                    (self.unusable)(&why);
                    return why;
                }
                Ok(Some(status)) => return format!("its process ended early ({status})"),
                Ok(None) => std::thread::sleep(ENDS_WITHIN / 100),
                Err(e) => return format!("{error}; {e}"),
            }
        }
        let _ = self.child.kill();
        format!("its process stopped answering ({error})")
    }
}

/// How long a process whose pipe failed may take to end.
const ENDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Starts `command` on a thread that lives as long as this process: Linux
/// ends a child with the thread that started it (`node_job`), and a job's
/// thread may end long before the process it started has no more jobs.
///
/// The wait for the answer allocates nothing. `Receiver::recv` allocates only
/// when it has to wait, so `HD_WORK`'s allocations would follow the scheduler.
// cost: one message each way per process.
fn spawn(command: Command) -> io::Result<NodeChild> {
    type Start = (Command, Sender<io::Result<NodeChild>>, std::thread::Thread);
    static STARTER: OnceLock<Mutex<Sender<Start>>> = OnceLock::new();
    let starter = STARTER.get_or_init(|| {
        let (starter, starts) = channel::<Start>();
        // cost: one thread per `hd` that starts a stage's Node; it sleeps.
        std::thread::spawn(move || {
            for (command, reply, waiting) in starts {
                // cost: one Node process per instance alive at once.
                let _ = reply.send(super::spawn(command, false));
                waiting.unpark();
            }
        });
        Mutex::new(starter)
    });
    let gone = || io::Error::other("the thread that starts Node is gone");
    let (reply, child) = channel();
    lock(starter)
        .send((command, reply, std::thread::current()))
        .map_err(|_| gone())?;
    loop {
        match child.try_recv() {
            Ok(child) => return child,
            Err(TryRecvError::Disconnected) => return Err(gone()),
            // The timeout is for a starter that ended with no answer.
            Err(TryRecvError::Empty) => std::thread::park_timeout(ENDS_WITHIN),
        }
    }
}

/// The text of a host's module.
fn module_text(name: &str) -> &'static str {
    HOST.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| *text)
        .expect("ruled out: scripts/ship-host.ts ships the stage host")
}

fn host_key() -> hd_base::Hash128 {
    let mut key = hd_base::StableHasher::new("stage-host-v1");
    for name in MODULES {
        key.hash(hd_base::hash128(module_text(name).as_bytes()));
    }
    key.finish()
}

fn host_dir(dir: &Path) -> PathBuf {
    dir.join(format!("host-{:032x}", host_key().0))
}

/// Writes the host's modules under `dir`, where [`NodeStages::new`] of `dir`
/// finds them, unless they are there.
///
/// # Errors
/// A module cannot be written.
pub fn keep_host(dir: &Path) -> Result<(), String> {
    write_host(&host_dir(dir))
}

/// Writes the host's modules to `dir`, named by their hash, unless they
/// are there. The module Node starts is last, so finding it means finding
/// all of them.
fn write_host(dir: &Path) -> Result<(), String> {
    let last = MODULES[MODULES.len() - 1];
    if dir.join(last).is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for name in MODULES {
        publish(&dir.join(name), module_text(name).as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "stages_tests.rs"]
mod tests;

//! The session of a REPL (spec `cli.repl.*`, docs/compiler/live-execution.md)
//! for the program `hd`, whose commands and rules say what to build and run
//! (`selfhost/src/command/session.hd` has the jobs): the loaded package, the
//! inputs, and the engine's [`ReplSession`], which holds the record of their
//! host calls.
//!
//! A session has a thread, with the stack a guest needs, that does one job at a
//! time. On a terminal Ctrl-C interrupts the input that runs through the
//! session's [`SessionStopper`]: an input that computes is stopped
//! (`cli.repl.stop`), and one that waits on the host is cancelled at once,
//! running its `defer` suites (`cli.repl.cancel`). The session picks which by
//! the input's state.
//!
//! Each input `N` builds as `repl#N` with `Goal::ReplInput`, importing
//! completed inputs through the driver's initialized session ABI. Its
//! runtime runs only that input. The runtime checkpoints completed state when
//! its active call record exceeds the threshold, retaining historical results
//! for `:reload`.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Goal, Host, OptLevel};
use hd_run::RunEnd;
use hd_run::journal::End;

use crate::engine::{EngineKind, HostIo, Ran, ReplSession, SessionStopper};
use crate::lsp_job::ask_of;
#[cfg(feature = "wasmtime")]
use crate::prompt::{self, Prompt};
use crate::{Wall, disk, report};

/// What a session has of its process, or of its test.
pub(crate) struct Given {
    /// Where the session starts; the working directory when there is none.
    cwd: Option<PathBuf>,
    /// The engine of a test's session, whatever the program names.
    kind: Option<EngineKind>,
    /// The guest's standard streams.
    io: HostIo,
    /// The cap of the journal, in bytes.
    journal_cap: usize,
    /// Has Ctrl-C stop the input that runs. What it gives lives as long as the
    /// session.
    stops: Box<dyn FnOnce(SessionStopper) -> Box<dyn std::any::Any + Send> + Send>,
}

impl Default for Given {
    fn default() -> Self {
        Given {
            cwd: None,
            kind: None,
            io: guest_io(),
            journal_cap: hd_run::journal::SESSION_CAP,
            stops: Box::new(on_interrupt),
        }
    }
}

/// This process's own streams, which the program `hd` shares.
#[cfg(feature = "wasmtime")]
fn guest_io() -> HostIo {
    HostIo::process()
}

/// The program's streams, since this process's own are the program's way to it
/// (`crate::launcher::serve`).
#[cfg(not(feature = "wasmtime"))]
fn guest_io() -> HostIo {
    HostIo {
        out: Box::new(Relay(1)),
        err: Box::new(Relay(2)),
        input: Some(Box::new(std::io::BufReader::new(Relay(3)))),
    }
}

/// One of the standard streams of the program `hd`, by the kind of what it is
/// asked.
#[cfg(not(feature = "wasmtime"))]
struct Relay(u8);

#[cfg(not(feature = "wasmtime"))]
impl std::io::Write for Relay {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut say = Writer::default();
        say.u8(self.0);
        say.blob(bytes);
        crate::asked::talk::ask(say.bytes).map_err(std::io::Error::other)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(not(feature = "wasmtime"))]
impl std::io::Read for Relay {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let mut say = Writer::default();
        say.u8(self.0);
        say.u32(u32::try_from(into.len()).unwrap_or(u32::MAX));
        let bytes = crate::asked::talk::ask(say.bytes).map_err(std::io::Error::other)?;
        let given = bytes.get(..into.len()).unwrap_or(&bytes);
        into[..given.len()].copy_from_slice(given);
        Ok(given.len())
    }
}

/// Ctrl-C reaches the process as SIGINT only while an input runs: at the
/// prompt the line editor reads it as a key. The handler stops or cancels the
/// input that runs and never ends the process; a stop while none runs is
/// dropped when the next input starts.
#[cfg(feature = "wasmtime")]
fn on_interrupt(stopper: SessionStopper) -> Box<dyn std::any::Any + Send> {
    let kinds = [hd_run::signals::Kind::Interrupt];
    match hd_run::signals::fallback(&kinds, move |_| stopper.stop()) {
        Ok(subscription) => Box::new(subscription),
        Err(error) => {
            eprintln!("warning: Ctrl-C cannot stop an input: {error}");
            Box::new(())
        }
    }
}

/// Only Wasmtime has a terminal's session.
#[cfg(not(feature = "wasmtime"))]
fn on_interrupt(_: SessionStopper) -> Box<dyn std::any::Any + Send> {
    Box::new(())
}

/// The session of one run of the program `hd`, and the terminal's editor.
#[derive(Default)]
pub(crate) struct Desk {
    given: Mutex<Given>,
    running: Mutex<Option<Running>>,
    #[cfg(feature = "wasmtime")]
    prompt: Prompt,
    /// Makes a test's lines, which it has in place of the terminal's.
    #[cfg(feature = "wasmtime")]
    lines: Mutex<Option<prompt::Open>>,
}

/// A job, and where its answer goes.
type Asked = (Vec<u8>, mpsc::Sender<Result<Vec<u8>, String>>);

struct Running {
    jobs: mpsc::Sender<Asked>,
    thread: JoinHandle<()>,
    /// What stops an input on Ctrl-C.
    _stops: Option<Box<dyn std::any::Any + Send>>,
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// The desk of a test's session.
    #[cfg(all(test, feature = "wasmtime"))]
    fn new(given: Given, lines: prompt::Open) -> Self {
        Desk {
            given: Mutex::new(given),
            lines: Mutex::new(Some(lines)),
            ..Desk::default()
        }
    }

    /// Has the terminal's editor go on (`Launcher.prompt!`).
    #[cfg(feature = "wasmtime")]
    pub(crate) fn prompt(&self, said: Vec<u8>) -> Result<Vec<u8>, String> {
        self.prompt.answer(said, || {
            let lines = lock(&self.lines).take();
            lines.unwrap_or_else(|| Box::new(prompt::editor))
        })
    }

    /// Starts a session on `kind` over the package `program`, or none
    /// ([`scope`]).
    pub(crate) fn open(
        &self,
        kind: EngineKind,
        terminal: bool,
        program: Option<disk::Program>,
    ) -> Result<Vec<u8>, String> {
        let given = std::mem::take(&mut *lock(&self.given));
        let cwd = match given.cwd {
            Some(cwd) => cwd,
            None => std::env::current_dir().map_err(|e| format!("the working directory: {e}"))?,
        };
        let program = scope(program, &cwd)?;
        let kind = given.kind.unwrap_or(kind);
        let (io, cap) = (given.io, given.journal_cap);
        let (jobs, asked) = mpsc::channel::<Asked>();
        let (start, started) = mpsc::channel();
        // The session has a store of its own, and one of them at a time writes
        // the record of the run.
        crate::join_publishing();
        let thread = std::thread::Builder::new()
            .name("hd-repl".into())
            .stack_size(kind.worker_stack(OptLevel::Dev).unwrap_or(8 * 1024 * 1024))
            // cost: one thread for each session.
            .spawn(move || {
                // Before the engine, so its inputs reuse earlier runs' functions.
                #[cfg(feature = "wasmtime")]
                let _code = crate::engine::code_cache();
                let mut shell = match Shell::new(kind, cwd, program, cap, io) {
                    Ok(shell) => shell,
                    Err(e) => {
                        let _ = start.send(Err(e));
                        return;
                    }
                };
                let _ = start.send(Ok(shell.session.stopper()));
                for (job, answer) in asked {
                    if answer.send(shell.answer(&job)).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the session thread: {e}"))?;
        let stopper = (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        *lock(&self.running) = Some(Running {
            jobs,
            thread,
            _stops: terminal.then(|| (given.stops)(stopper)),
        });
        Ok(Vec::new())
    }

    /// The answer to a job of the session, which `close` ends.
    pub(crate) fn answer(&self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        let ended = || "the session ended".to_owned();
        let answer = {
            let running = lock(&self.running);
            let (send, answer) = mpsc::channel();
            let running = running.as_ref().ok_or_else(ended)?;
            running.jobs.send((job, send)).map_err(|_| ended())?;
            answer
        };
        let answer = answer.recv().map_err(|_| ended())??;
        if answer.is_empty() {
            // The thread ends once nothing can send it a job.
            if let Some(Running { jobs, thread, .. }) = lock(&self.running).take() {
                drop(jobs);
                let _ = thread.join();
            }
        }
        Ok(answer)
    }
}

/// What a session in `cwd` uses: the package `program`, or outside any only
/// `std`. The command has reported the package's problems.
fn scope(program: Option<disk::Program>, cwd: &Path) -> Result<disk::Program, String> {
    let Some(mut program) = program else {
        return disk::no_package(cwd);
    };
    program.problems.clear();
    Ok(program.with_entry("src/lib.hd"))
}

/// The pipeline of every module a session builds (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5): the
/// REPL runs unoptimized, on the default backend.
#[cfg(all(test, feature = "wasmtime"))]
pub(crate) const PIPELINE: crate::Pipeline =
    crate::Pipeline::of(crate::engine::EngineKind::Wasmtime, false);

/// What the session thread does for the program: the engine's session, which
/// holds the journal, and what builds its inputs.
struct Shell {
    session: ReplSession,
    /// Where the session started, which `:reload` loads its scope from.
    cwd: PathBuf,
    program: disk::Program,
    store: crate::work::Store,
    /// Validated interfaces of the package, kept until `:reload`.
    reuse: hd_driver::Reuse,
    /// Source/check entries and initialized code ABI of completed inputs.
    metadata: hd_driver::Session,
    /// The text of each input that the program keeps, by number; each one's file
    /// is among `program`'s sources.
    inputs: BTreeMap<u32, String>,
    /// The last build's program, and what it adds to `metadata`.
    built: Option<(Vec<u8>, Option<hd_driver::Session>)>,
    /// The last run about a name.
    asked: Option<Answered>,
}

impl Shell {
    fn new(
        kind: EngineKind,
        cwd: PathBuf,
        program: disk::Program,
        journal_cap: usize,
        io: HostIo,
    ) -> Result<Shell, String> {
        let mut session = ReplSession::new(kind, io, &cwd)?;
        session.set_journal_cap(journal_cap);
        Ok(Shell {
            session,
            cwd,
            program,
            store: crate::disk_store(),
            reuse: hd_driver::Reuse::default(),
            metadata: hd_driver::Session::linked(),
            inputs: BTreeMap::new(),
            built: None,
            asked: None,
        })
    }

    /// The answer to a job of the session. Only that of `close` is empty.
    fn answer(&mut self, job: &[u8]) -> Result<Vec<u8>, String> {
        let mut r = Reader::new(job);
        let joined = r.u8();
        let dropped = numbers(&mut r);
        let kept: Vec<_> = (0..r.count()).map(|_| (r.u32(), r.str())).collect();
        let kind = r.str();
        if joined != 0 {
            self.commit(joined == 2);
        }
        for number in dropped {
            self.inputs.remove(&number);
            (self.program.sources).remove_synthetic(&hd_project::repl_file(number));
        }
        for (number, text) in kept {
            self.keep(number, text);
        }
        let mut out = Writer::default();
        match kind {
            "build" => {
                let (number, failed) = (r.u32(), numbers(&mut r));
                let found = self.build(number, &failed, r.u8() == 1);
                out.u8(self.built.is_some().into());
                out.bytes.extend(encode(&found));
            }
            "run" => {
                let (live, before) = (numbers(&mut r).pop(), numbers(&mut r).pop());
                match self.run(live, before) {
                    Ok(ran) => {
                        out.u8(1);
                        put_ran(&mut out, ran);
                    }
                    Err(why) => {
                        out.u8(0);
                        out.str(&why);
                    }
                }
                self.put_state(&mut out);
                // The input's output that ends without a line ending shows
                // before the next prompt.
                let _ = std::io::stdout().flush();
            }
            "clear" => {
                self.session.clear()?;
                self.put_state(&mut out);
            }
            "load" => {
                self.load(crate::asked::taken(&mut r)?)?;
                self.put_state(&mut out);
            }
            "ask" => {
                let (number, failed, line) = (r.u32(), numbers(&mut r), r.str());
                let (ask, offset) = (ask_of(r.u8())?, r.u32());
                out.blob(self.ask(number, &failed, line, ask, offset));
            }
            "source" => {
                let module = r.str();
                let file = self.asked.as_ref().and_then(|ran| ran.file(module));
                out.u8(file.is_some().into());
                if let Some((_, text)) = file {
                    out.str(text);
                }
            }
            "close" => {}
            _ => return Err(format!("a session has no job `{kind}`")),
        }
        if r.ok() && r.at_end() {
            return Ok(out.bytes);
        }
        Err("a malformed job for the session".to_owned())
    }

    /// Whether the record of host calls has room, and whether it became full
    /// since this was asked last.
    fn put_state(&mut self, out: &mut Writer) {
        out.u8(self.session.recording().into());
        out.u8(self.session.take_journal_notice().into());
    }

    /// Puts input `number` among the session's sources.
    fn keep(&mut self, number: u32, text: &str) {
        (self.program.sources).add_synthetic(&hd_project::repl_file(number), text);
        self.inputs.insert(number, text.to_owned());
    }

    /// Makes the last build's names the session's, beside the ones it has or,
    /// `afresh`, in place of them.
    fn commit(&mut self, afresh: bool) {
        if afresh {
            self.metadata = hd_driver::Session::linked();
        }
        if let Some(added) = self.built.as_mut().and_then(|(_, added)| added.take()) {
            self.metadata.add(added);
        }
    }

    /// Builds the program of input `number`: every input that the program keeps,
    /// as one module, with those of `failed` hidden from later ones
    /// (`hd_driver::Packages::failed_inputs`). It builds over `metadata`, which
    /// has the earlier inputs, or `afresh` all of them from the first. What it
    /// reports, named `repl#N:LINE:COL`: what input `number` has, and every
    /// error.
    fn build(&mut self, number: u32, failed: &[u32], afresh: bool) -> Vec<report::Diag> {
        let clock = Wall(Instant::now());
        let host = Host {
            std: self.program.std,
            render_tir: &[],
            sources: &self.program.sources,
            store: &self.store,
            clock: &clock,
            executor: crate::executor(),
        };
        let empty;
        let metadata = if afresh {
            empty = hd_driver::Session::linked();
            &empty
        } else {
            &self.metadata
        };
        let packages = hd_driver::Packages {
            target: self.session.kind().target(),
            level: OptLevel::Dev,
            session: Some(metadata),
            reuse: Some(&self.reuse),
            inputs_from: Some(if afresh { 1 } else { number }),
            failed_inputs: failed,
            ..self.program.packages()
        };
        let goal = Goal::ReplInput { input: number };
        let out = hd_driver::build_packages(&host, &self.program.package, &packages, &goal);
        crate::note_built(&out);
        let file = hd_project::repl_file(number);
        let mut found = hd_driver::diagnostics::for_input(report::from_output(&out, None), &file);
        report::relocate(&mut found, |f| self.program.sources.display(f));
        self.built = None;
        if !found.iter().any(report::Diag::is_error) {
            match out.wasm {
                Some(wasm) => self.built = Some((wasm, out.session_added)),
                None => found.push(report::Diag::error(None, "no Wasm produced").at(&file, None)),
            }
        }
        found
    }

    /// Runs the last build: replays the inputs before `before`, or all, and
    /// then runs input `live`.
    fn run(&mut self, live: Option<u32>, before: Option<u32>) -> Result<Ran, String> {
        let (wasm, _) = self.built.as_ref().ok_or("nothing is built")?;
        let sources: Vec<(u32, &str)> = (self.inputs.iter())
            .filter(|(n, _)| before.is_none_or(|before| **n < before))
            .map(|(n, text)| (*n, text.as_str()))
            .collect();
        self.session.run(wasm, &sources, live)
    }

    /// Puts the session over its package as `program` has it now.
    fn load(&mut self, program: Option<disk::Program>) -> Result<(), String> {
        let mut program = scope(program, &self.cwd)?;
        for (n, text) in &self.inputs {
            (program.sources).add_synthetic(&hd_project::repl_file(*n), text);
        }
        self.program = program;
        self.reuse = hd_driver::Reuse::default();
        Ok(())
    }

    /// The front stage's answer about byte `offset` of `line`, read as input
    /// `number`. Cost: one run that checks that input alone.
    fn ask(&mut self, number: u32, failed: &[u32], line: &str, ask: Ask, offset: u32) -> &[u8] {
        let file = hd_project::repl_file(number);
        let clock = Wall(Instant::now());
        let host = Host {
            std: self.program.std,
            render_tir: &[],
            sources: &self.program.sources,
            store: &self.store,
            clock: &clock,
            executor: crate::executor(),
        };
        let packages = hd_driver::Packages {
            target: self.session.kind().target(),
            level: OptLevel::Dev,
            session: Some(&self.metadata),
            reuse: Some(&self.reuse),
            inputs_from: Some(number),
            failed_inputs: failed,
            ..self.program.packages()
        };
        let query = Query {
            file: file.clone(),
            offset,
            ask,
        };
        let ran = analyze(
            &host,
            &self.program.package,
            packages,
            &[(&file, line)],
            query,
        );
        &self.asked.insert(ran).answer
    }
}

fn numbers(r: &mut Reader<'_>) -> Vec<u32> {
    (0..r.count()).map(|_| r.u32()).collect()
}

/// What a run did, as `read_ran` of `session.hd` reads it.
fn put_ran(out: &mut Writer, ran: Ran) {
    out.u32(u32::try_from(ran.kept.len()).unwrap_or(u32::MAX));
    for list in [&ran.skipped, &ran.dropped] {
        out.len_of(list);
        for n in list {
            out.u32(*n);
        }
    }
    out.str(ran.reason.as_deref().unwrap_or_default());
    let Some((outcome, end)) = ran.live else {
        return out.u8(0);
    };
    out.u8(match end {
        End::Exit(0) => 1,
        End::Exit(_) | End::Trapped | End::Failed => 2,
        End::Stopped => 3,
        End::Cancelled => 4,
    });
    out.str(match &outcome {
        RunEnd::Internal(why) => why,
        _ => "",
    });
}

#[cfg(all(test, feature = "wasmtime"))]
#[path = "repl_tests.rs"]
mod tests;

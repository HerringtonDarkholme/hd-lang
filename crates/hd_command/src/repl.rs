//! The session of a REPL (spec `cli.repl.*`, docs/compiler/live-execution.md)
//! for the program `hd`, whose commands and rules say what to build and run
//! (`selfhost/src/command/session.hd` has the jobs): the loaded package, the
//! inputs, and Wasmtime's session, which holds the record of their host calls.
//! On Node that session is a process of the program `hd`.
//!
//! A session has a thread, with the stack a guest needs, that does one job at a
//! time. On a terminal Ctrl-C interrupts the input that runs through the
//! session's [`hd_run_wasmtime::Stopper`]: an input that computes is stopped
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
#[cfg(feature = "wasmtime")]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Goal, Host, OptLevel};
#[cfg(feature = "wasmtime")]
use hd_run::{RunEnd, journal::End};

use crate::engine::EngineKind;
use crate::lsp_job::ask_of;
#[cfg(feature = "wasmtime")]
use crate::prompt::Prompt;
use crate::{Wall, disk, report};

/// Ctrl-C reaches the process as SIGINT only while an input compiles or runs:
/// at the prompt the line editor reads it as a key. The handler stops or
/// cancels the input and never ends the process; any stale stop is cleared
/// when the session takes the next line at the prompt (#3413).
#[cfg(feature = "wasmtime")]
fn on_interrupt(stopper: hd_run_wasmtime::Stopper) -> Box<dyn std::any::Any + Send> {
    let kinds = [hd_run::signals::Kind::Interrupt];
    match hd_run::signals::fallback(&kinds, move |_| stopper.stop()) {
        Ok(subscription) => Box::new(subscription),
        Err(error) => {
            eprintln!("warning: Ctrl-C cannot stop an input: {error}");
            Box::new(())
        }
    }
}

/// The session of one run of the program `hd`, and the terminal's editor.
#[derive(Default)]
pub(crate) struct Desk {
    running: Mutex<Option<Running>>,
    #[cfg(feature = "wasmtime")]
    prompt: Prompt,
}

/// A job, and where its answer goes: none to the one that ends the session.
type Asked = (Vec<u8>, mpsc::Sender<Result<Option<Vec<u8>>, String>>);

struct Running {
    jobs: mpsc::Sender<Asked>,
    thread: JoinHandle<()>,
    #[cfg(feature = "wasmtime")]
    stopper: Option<hd_run_wasmtime::Stopper>,
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// Has the terminal's editor go on (`Launcher.prompt!`).
    #[cfg(feature = "wasmtime")]
    pub(crate) fn prompt(&self, said: Vec<u8>) -> Result<Vec<u8>, String> {
        // Clear any stop left over while idle or from a failed compile before
        // taking a new line; once Enter leaves raw mode, a Ctrl-C pressed
        // while the line compiles stays set until the input runs (#3413).
        if said.first() == Some(&0)
            && let Some(running) = lock(&self.running).as_ref()
            && let Some(stopper) = &running.stopper
        {
            stopper.clear();
        }
        self.prompt.answer(said)
    }

    /// Starts a session on `kind` over the package `program`, or none
    /// ([`scope`]).
    #[cfg_attr(
        not(feature = "wasmtime"),
        expect(unused_variables, reason = "only Wasmtime has a terminal's session")
    )]
    pub(crate) fn open(
        &self,
        kind: EngineKind,
        terminal: bool,
        program: Option<disk::Program>,
    ) -> Result<Vec<u8>, String> {
        let cwd = std::env::current_dir().map_err(|e| format!("the working directory: {e}"))?;
        let program = scope(program, &cwd)?;
        let (jobs, asked) = mpsc::channel::<Asked>();
        #[cfg(feature = "wasmtime")]
        let (start, started) = mpsc::channel::<Result<Option<hd_run_wasmtime::Stopper>, String>>();
        #[cfg(not(feature = "wasmtime"))]
        let (start, started) = mpsc::channel::<Result<(), String>>();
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
                let mut shell = Shell::new(kind, cwd, program);
                #[cfg(feature = "wasmtime")]
                if kind == EngineKind::Wasmtime {
                    match crate::engine::session() {
                        Ok(session) => shell.session = Some(Box::new(session)),
                        Err(e) => {
                            let _ = start.send(Err(e));
                            return;
                        }
                    }
                }
                #[cfg(feature = "wasmtime")]
                let stopper = shell.session.as_ref().map(|session| session.stopper());
                #[cfg(feature = "wasmtime")]
                let _stops = stopper
                    .as_ref()
                    .filter(|_| terminal)
                    .map(|stopper| on_interrupt(stopper.clone()));
                #[cfg(feature = "wasmtime")]
                let _ = start.send(Ok(stopper));
                #[cfg(not(feature = "wasmtime"))]
                let _ = start.send(Ok(()));
                for (job, answer) in asked {
                    if answer.send(shell.answer(&job)).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the session thread: {e}"))?;
        #[cfg(feature = "wasmtime")]
        let stopper = (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        #[cfg(not(feature = "wasmtime"))]
        (started.recv()).map_err(|_| "the session thread ended".to_owned())??;
        *lock(&self.running) = Some(Running {
            jobs,
            thread,
            #[cfg(feature = "wasmtime")]
            stopper,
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
        if answer.is_none() {
            // The thread ends once nothing can send it a job.
            if let Some(Running { jobs, thread, .. }) = lock(&self.running).take() {
                drop(jobs);
                let _ = thread.join();
            }
        }
        Ok(answer.unwrap_or_default())
    }
}

/// What a session in `cwd` uses: the package `program`, or outside any only
/// `std`.
fn scope(program: Option<disk::Program>, cwd: &Path) -> Result<disk::Program, String> {
    program.map_or_else(
        || disk::no_package(cwd),
        |program| Ok(program.with_entry("src/lib.hd")),
    )
}

/// What the session thread does for the program: the engine's session, which
/// holds the journal, and what builds its inputs.
struct Shell {
    kind: EngineKind,
    /// None on Node, whose session is the program's
    /// (`selfhost/src/command/node_session.hd`).
    #[cfg(feature = "wasmtime")]
    session: Option<Box<hd_run_wasmtime::WasmtimeSession>>,
    /// Where the session started, which `:reload` loads its scope from.
    cwd: PathBuf,
    program: disk::Program,
    store: crate::kept::Store,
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
    fn new(kind: EngineKind, cwd: PathBuf, program: disk::Program) -> Shell {
        Shell {
            kind,
            #[cfg(feature = "wasmtime")]
            session: None,
            cwd,
            program,
            store: crate::disk_store(),
            metadata: hd_driver::Session::linked(),
            inputs: BTreeMap::new(),
            built: None,
            asked: None,
        }
    }

    /// The answer to a job of the session; `close` has none.
    fn answer(&mut self, job: &[u8]) -> Result<Option<Vec<u8>>, String> {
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
            "program" => {
                let (wasm, _) = self.built.as_ref().ok_or("nothing is built")?;
                let path = r.str();
                // cost: the program's bytes, once.
                std::fs::write(path, wasm).map_err(|e| format!("{path}: {e}"))?;
            }
            #[cfg(feature = "wasmtime")]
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
                self.put_state(&mut out)?;
                // The input's output that ends without a line ending shows
                // before the next prompt.
                let _ = std::io::stdout().flush();
            }
            #[cfg(feature = "wasmtime")]
            "clear" => {
                self.session()?.clear()?;
                self.put_state(&mut out)?;
            }
            "load" => self.load(crate::asked::taken(&mut r)?)?,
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
            return Ok((kind != "close").then_some(out.bytes));
        }
        Err("a malformed job for the session".to_owned())
    }

    #[cfg(feature = "wasmtime")]
    fn session(&mut self) -> Result<&mut hd_run_wasmtime::WasmtimeSession, String> {
        let session = self.session.as_deref_mut();
        session.ok_or_else(|| "internal: the session runs on Node".to_owned())
    }

    /// Whether the record of host calls has room, and whether it became full
    /// since this was asked last.
    #[cfg(feature = "wasmtime")]
    fn put_state(&mut self, out: &mut Writer) -> Result<(), String> {
        let session = self.session()?;
        out.u8(session.journal().is_some().into());
        out.u8(session.take_journal_notice().into());
        Ok(())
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
    /// reports is named `repl#N:LINE:COL`.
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
            target: self.kind.target(),
            level: OptLevel::Dev,
            session: Some(metadata),
            inputs_from: Some(if afresh { 1 } else { number }),
            failed_inputs: failed,
            ..self.program.packages()
        };
        let goal = Goal::ReplInput { input: number };
        let out = hd_driver::build_packages(&host, &self.program.package, &packages, &goal);
        // A session that is killed leaves what its inputs took to compile.
        self.store.publish();
        let mut found = out.reports.clone();
        self.built = None;
        if !found.iter().any(report::Diag::is_error) {
            if let Some(wasm) = out.wasm {
                self.built = Some((wasm, out.session_added));
            } else {
                let file = hd_project::repl_file(number);
                found.push(report::Diag::error(None, "no Wasm produced").at(&file, None));
            }
        }
        found
    }

    /// Runs the last build: replays the inputs before `before`, or all, and
    /// then runs input `live`.
    #[cfg(feature = "wasmtime")]
    fn run(
        &mut self,
        live: Option<u32>,
        before: Option<u32>,
    ) -> Result<hd_run_wasmtime::Ran, String> {
        let (wasm, _) = self.built.as_ref().ok_or("nothing is built")?;
        let sources: Vec<(u32, &str)> = (self.inputs.iter())
            .filter(|(n, _)| before.is_none_or(|before| **n < before))
            .map(|(n, text)| (*n, text.as_str()))
            .collect();
        let session = self.session.as_mut();
        let session = session.ok_or("internal: the session runs on Node")?;
        session.run(wasm, &sources, live)
    }

    /// Puts the session over its package as `program` has it now.
    fn load(&mut self, program: Option<disk::Program>) -> Result<(), String> {
        let mut program = scope(program, &self.cwd)?;
        for (n, text) in &self.inputs {
            (program.sources).add_synthetic(&hd_project::repl_file(*n), text);
        }
        self.program = program;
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
            target: self.kind.target(),
            level: OptLevel::Dev,
            session: Some(&self.metadata),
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
#[cfg(feature = "wasmtime")]
fn put_ran(out: &mut Writer, ran: hd_run_wasmtime::Ran) {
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

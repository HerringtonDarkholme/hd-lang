//! The REPL (spec `cli.repl.*`, docs/compiler/live-execution.md): `hd` with no
//! arguments on a terminal (`cli.repl.open.terminal`). It runs on wasmtime
//! for terminal input; scripted sessions also run on Node.
//!
//! Its rules are an hd program (`selfhost/src/lsp/repl.hd`): when an input is
//! complete, what a command does, which inputs the session keeps, and what Tab
//! offers. This reads lines, and builds and runs what that says.
//!
//! Two threads share the work. The main thread reads inputs at the prompt
//! ([`Lines`]: rustyline on a terminal, a script in tests) and waits while
//! an input runs; Ctrl-C then interrupts the input through its session's
//! [`SessionStopper`]: an input that computes is stopped (`cli.repl.stop`), and
//! one that waits on the host is cancelled at once, running its `defer`
//! suites (`cli.repl.cancel`). The session picks which by the input's
//! state. The session thread, with the stack a guest needs, owns the rules'
//! program and the [`ReplSession`], and does one [`Job`] at a time: a line
//! read, a word to complete, an input to run.
//!
//! Each input `N` builds as `repl#N` with `Goal::ReplInput`, importing
//! completed inputs through the driver's initialized session ABI. Its
//! runtime runs only that input. The runtime checkpoints completed state when
//! its active call record exceeds the threshold, retaining historical results
//! for `:reload`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Instant;

use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Goal, Host, OptLevel};
use hd_run::RunEnd;
use hd_run::journal::End;
use hd_stages::fields::{Answer, Job};

use crate::editor::{Stage, ask_of, outcome, reply};
use crate::engine::{EngineKind, HostIo, Ran, ReplSession, SessionStopper};
use crate::{HD_FAILURE, Wall, disk, report};

#[cfg(feature = "wasmtime")]
mod prompt;

/// How large a session may grow: its journal's cap in bytes. Tests lower
/// it.
#[derive(Clone, Copy)]
pub(crate) struct Bounds {
    pub(crate) journal_cap: usize,
}

impl Default for Bounds {
    fn default() -> Bounds {
        Bounds {
            journal_cap: hd_run::journal::SESSION_CAP,
        }
    }
}

/// The way to the session thread for a job of the rules' program
/// (`selfhost/src/lsp/job.hd`), which it answers when the job is done.
#[derive(Clone)]
pub(crate) struct Rules(mpsc::Sender<Asked>);

/// A job, and where its answer goes.
type Asked = (Vec<u8>, mpsc::Sender<Result<Vec<u8>, String>>);

impl Rules {
    /// The answer to `job`. Cost: a job on another thread, which waits for
    /// nothing while a line is read.
    fn ask(&self, job: Job) -> Result<Vec<u8>, String> {
        let (send, answer) = mpsc::channel();
        let ended = || "the session ended".to_owned();
        (self.0.send((job.finish(), send))).map_err(|_| ended())?;
        answer.recv().map_err(|_| ended())?
    }

    /// What to do after `job`, whose answer says that.
    fn next(&self, job: Job) -> Result<Next, String> {
        let answer = self.ask(job)?;
        let mut answer = Answer::new(&answer);
        Ok(match answer.text()? {
            "read" => Next::Read {
                prompt: answer.text()?.to_owned(),
                typed: answer.text()?.to_owned(),
            },
            "run" => Next::Run,
            _ => Next::Quit,
        })
    }

    /// `line` in color.
    #[cfg(feature = "wasmtime")]
    fn painted(&self, line: &str) -> Result<String, String> {
        let mut job = Job::new("paint");
        job.text(line);
        Answer::new(&self.ask(job)?).text().map(str::to_owned)
    }

    /// Where the word before byte `at` of `line` starts, and what completes
    /// it.
    #[cfg(feature = "wasmtime")]
    fn complete(&self, line: &str, at: usize) -> Result<(usize, Vec<String>), String> {
        let mut job = Job::new("tab");
        job.text(line);
        job.number(at);
        let answer = self.ask(job)?;
        let mut answer = Answer::new(&answer);
        Ok((answer.number()?, answer.texts()?))
    }
}

/// What the rules say to do next.
enum Next {
    /// Read a line after `prompt`, with `typed` already there: the
    /// indentation a continuation line starts with.
    Read {
        prompt: String,
        typed: String,
    },
    /// Run what was read, and start again.
    Run,
    Quit,
}

/// What reading one line at a prompt gave.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Text(String),
    /// Ctrl-C at the prompt: the input so far is dropped.
    #[cfg(feature = "wasmtime")]
    Interrupted,
    /// Ctrl-D at an empty prompt, or the end of a script.
    Eof,
}

/// Where the REPL reads its lines: the terminal's line editor, or in tests
/// a script.
pub(crate) trait Lines {
    /// Reads one line after `prompt`, with `initial` already typed: the
    /// indentation a continuation line starts with.
    fn read(&mut self, prompt: &str, initial: &str) -> Line;
    /// Remembers a line for the session's history (no history file).
    fn remember(&mut self, line: &str);
    /// Takes the way to the rules, for what a key press needs of them; `None`
    /// at the session's end.
    fn follow(&mut self, _rules: Option<Rules>) {}
}

/// The terminal's line editor, with the session's history in memory, and
/// where warnings go while it reads a line: its external printer, which
/// prints above the prompt and draws the line again (`cli.repl.warnings`).
/// `None` when the terminal has no external printer; a warning then waits
/// for the line to be read.
#[cfg(feature = "wasmtime")]
struct Editor {
    editor: rustyline::Editor<prompt::Helper, rustyline::history::DefaultHistory>,
    printer: Option<std::sync::mpsc::Sender<String>>,
}

#[cfg(feature = "wasmtime")]
impl Editor {
    fn new(
        mut editor: rustyline::Editor<prompt::Helper, rustyline::history::DefaultHistory>,
    ) -> Self {
        let printer = editor.create_external_printer().ok().and_then(|mut out| {
            use rustyline::ExternalPrinter as _;
            // The printer's own thread: a print waits until the editor next
            // polls its input, which a Tab completion still running holds
            // up, so the completion never waits on it.
            let (to, lines) = std::sync::mpsc::channel::<String>();
            std::thread::Builder::new()
                .name("hd-repl-warnings".into())
                // cost: one thread per REPL session, idle but for warnings.
                .spawn(move || {
                    for line in lines {
                        let _ = out.print(format!("{line}\n"));
                    }
                })
                .ok()?;
            Some(to)
        });
        Editor { editor, printer }
    }
}

#[cfg(feature = "wasmtime")]
impl Lines for Editor {
    fn read(&mut self, prompt: &str, initial: &str) -> Line {
        // Without a printer, a warning waits for the read: printed now it
        // would land inside the line.
        let (held, waiting) = std::sync::mpsc::channel();
        crate::route_warnings(Some(self.printer.clone().unwrap_or(held)));
        let line = match self.editor.readline_with_initial(prompt, (initial, "")) {
            Ok(text) => Line::Text(text),
            Err(rustyline::error::ReadlineError::Interrupted) => Line::Interrupted,
            // Ctrl-D, or a terminal that went away.
            Err(_) => Line::Eof,
        };
        crate::route_warnings(None);
        for warning in waiting.try_iter() {
            eprintln!("{warning}");
        }
        line
    }

    fn remember(&mut self, line: &str) {
        let _ = self.editor.add_history_entry(line);
    }

    fn follow(&mut self, rules: Option<Rules>) {
        if let Some(helper) = self.editor.helper_mut() {
            helper.rules = rules;
        }
    }
}

/// The streams of a session: the guest's standard streams, and where the
/// REPL writes diagnostics and its own messages.
pub(crate) struct Streams {
    pub(crate) io: HostIo,
    pub(crate) diags: Box<dyn Write + Send>,
}

/// `hd` on a terminal: a session in the package around the working
/// directory, or outside any package, until Ctrl-D or `:quit`.
#[cfg(feature = "wasmtime")]
pub(crate) fn command() -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => return crate::fail(&format!("the working directory: {e}")),
    };
    let program = match disk::load_session(&cwd) {
        Ok(program) => program,
        Err(e) => return crate::fail(&e),
    };
    let mut rep = report::Reporter::stderr(false);
    if rep.diags(&program.problems) {
        return rep.finish(HD_FAILURE);
    }
    let config = rustyline::Config::builder().auto_add_history(false).build();
    let mut editor = match rustyline::Editor::with_config(config) {
        Ok(editor) => editor,
        Err(e) => return crate::fail(&format!("the terminal: {e}")),
    };
    editor.set_helper(Some(prompt::Helper::new(prompt::color_enabled())));
    let streams = Streams {
        io: HostIo::process(),
        diags: Box::new(std::io::stderr()),
    };
    // Ctrl-C reaches the process as SIGINT only while an input runs: at the
    // prompt the line editor reads it as a key. The handler stops or
    // cancels the input that runs and never ends the process; a stop while
    // none runs is dropped when the next input starts.
    let mut signal_subscription = Vec::new();
    let on_start = |stopper: SessionStopper| match hd_run::signals::fallback(
        &[hd_run::signals::Kind::Interrupt],
        move |_| stopper.stop(),
    ) {
        Ok(subscription) => signal_subscription = subscription,
        Err(error) => eprintln!("warning: Ctrl-C cannot stop an input: {error}"),
    };
    let bounds = Bounds::default();
    let result = run(
        &mut Editor::new(editor),
        &cwd,
        program,
        streams,
        bounds,
        on_start,
    );
    drop(signal_subscription);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => crate::fail(&e),
    }
}

/// The lines of a session script (`hd --repl FILE`): each input line is
/// echoed after its prompt, as a terminal shows what a user typed, so the
/// standard output is the session's transcript (`cli.repl.script.echo`).
struct ScriptLines {
    lines: std::vec::IntoIter<String>,
}

impl Lines for ScriptLines {
    fn read(&mut self, prompt: &str, _initial: &str) -> Line {
        let Some(line) = self.lines.next() else {
            return Line::Eof;
        };
        let prompt = prompt.trim_end();
        let mut out = std::io::stdout().lock();
        let _ = if line.is_empty() {
            writeln!(out, "{prompt}")
        } else {
            writeln!(out, "{prompt} {line}")
        };
        let _ = out.flush();
        Line::Text(line)
    }

    fn remember(&mut self, _line: &str) {}
}

/// `hd --repl FILE` (`cli.repl.script`): a session over the lines of
/// `file`, in the package around the working directory or outside any
/// package, until the end of `file` or `:quit`.
pub(crate) fn script(file: &Path, kind: EngineKind) -> ExitCode {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) => return crate::fail(&format!("{}: {e}", file.display())),
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => return crate::fail(&format!("the working directory: {e}")),
    };
    let program = match disk::load_session(&cwd) {
        Ok(program) => program,
        Err(e) => return crate::fail(&e),
    };
    let mut rep = report::Reporter::stderr(false);
    if rep.diags(&program.problems) {
        return rep.finish(HD_FAILURE);
    }
    let streams = Streams {
        io: HostIo::process(),
        diags: Box::new(std::io::stderr()),
    };
    let mut lines = ScriptLines {
        lines: text
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .into_iter(),
    };
    match run_on(
        kind,
        &mut lines,
        &cwd,
        program,
        streams,
        Bounds::default(),
        |_| {},
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => crate::fail(&e),
    }
}

/// The session loop: reads inputs from `lines` until its end or `:quit`,
/// and runs each in a session over `program`, loaded from `cwd`, within
/// `bounds`. `:reload` loads the session's
/// scope from `cwd` again. `on_start` gets the session's stopper before the
/// first input. `Err` is a session that could not start or whose thread
/// ended.
#[cfg(feature = "wasmtime")]
pub(crate) fn run(
    lines: &mut dyn Lines,
    cwd: &Path,
    program: disk::Program,
    streams: Streams,
    bounds: Bounds,
    on_start: impl FnOnce(SessionStopper),
) -> Result<(), String> {
    run_on(
        EngineKind::Wasmtime,
        lines,
        cwd,
        program,
        streams,
        bounds,
        on_start,
    )
}

fn run_on(
    kind: EngineKind,
    lines: &mut dyn Lines,
    cwd: &Path,
    program: disk::Program,
    streams: Streams,
    bounds: Bounds,
    on_start: impl FnOnce(SessionStopper),
) -> Result<(), String> {
    let cwd = cwd.to_path_buf();
    let (send_job, jobs) = mpsc::channel::<Asked>();
    let (send_start, started) = mpsc::channel::<Result<SessionStopper, String>>();
    let thread = std::thread::Builder::new()
        .name("hd-repl".into())
        .stack_size(kind.worker_stack(OptLevel::Dev).unwrap_or(8 * 1024 * 1024))
        .spawn(move || {
            // Before the engine, so its inputs reuse earlier runs' functions.
            #[cfg(feature = "wasmtime")]
            let _code = crate::engine::code_cache();
            let mut shell = match Shell::new(kind, cwd, program, bounds, streams) {
                Ok(shell) => shell,
                Err(e) => {
                    let _ = send_start.send(Err(e));
                    return;
                }
            };
            let _ = send_start.send(Ok(shell.session.stopper()));
            let mut stage = Stage::default();
            for (job, answer) in jobs {
                let done = stage.run(job, &mut |kind, asked| shell.answer(kind, asked));
                let _ = shell.diags.flush();
                if answer.send(done).is_err() {
                    return;
                }
            }
        })
        .map_err(|e| format!("the session thread: {e}"))?;
    let stopper = started
        .recv()
        .map_err(|_| "the session thread ended".to_owned())??;
    on_start(stopper);
    let rules = Rules(send_job);
    lines.follow(Some(rules.clone()));
    let result = read(lines, &rules);
    // The thread ends once nothing can send it a job.
    drop(rules);
    lines.follow(None);
    let _ = thread.join();
    result
}

/// Reads inputs and has each run, until the end of the lines or `:quit`.
fn read(lines: &mut dyn Lines, rules: &Rules) -> Result<(), String> {
    let mut next = rules.next(Job::new("start"))?;
    loop {
        next = match next {
            Next::Read { prompt, typed } => match lines.read(&prompt, &typed) {
                Line::Text(line) => {
                    if !line.trim().is_empty() {
                        lines.remember(&line);
                    }
                    let mut job = Job::new("typed");
                    job.text(&line);
                    rules.next(job)?
                }
                #[cfg(feature = "wasmtime")]
                Line::Interrupted => rules.next(Job::new("start"))?,
                Line::Eof => return Ok(()),
            },
            Next::Run => {
                rules.ask(Job::new("run"))?;
                // The input's output that ends without a line ending shows
                // before the next prompt.
                let _ = std::io::stdout().flush();
                rules.next(Job::new("start"))?
            }
            Next::Quit => return Ok(()),
        };
    }
}

/// The pipeline of every module a session builds (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5): the
/// REPL runs unoptimized, on the default backend.
#[cfg(all(test, feature = "wasmtime"))]
pub(crate) const PIPELINE: crate::Pipeline =
    crate::Pipeline::of(crate::engine::EngineKind::Wasmtime, false);

/// What the session thread does for the rules: the engine's session, which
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
    /// The text of each input that the rules keep, by number; each one's file
    /// is among `program`'s sources.
    inputs: BTreeMap<u32, String>,
    /// The last build's program, and what it adds to `metadata`.
    built: Option<(Vec<u8>, Option<hd_driver::Session>)>,
    /// The last run about a name.
    asked: Option<Answered>,
    diags: Box<dyn Write + Send>,
}

impl Shell {
    fn new(
        kind: EngineKind,
        cwd: PathBuf,
        program: disk::Program,
        bounds: Bounds,
        streams: Streams,
    ) -> Result<Shell, String> {
        let mut session = ReplSession::new(kind, streams.io, &cwd)?;
        session.set_journal_cap(bounds.journal_cap);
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
            diags: streams.diags,
        })
    }

    /// Answers one question of the rules (`Session` in
    /// `selfhost/src/lsp/repl.hd`).
    fn answer(&mut self, kind: &str, asked: &mut Answer<'_>) -> Result<Vec<u8>, String> {
        Ok(match kind {
            "keep" => {
                self.keep(asked.number()?, asked.text()?);
                Vec::new()
            }
            "drop" => {
                for number in asked.list(Answer::number)? {
                    self.inputs.remove(&number);
                    (self.program.sources).remove_synthetic(&hd_project::repl_file(number));
                }
                Vec::new()
            }
            "build" => {
                let (number, afresh) = (asked.number()?, asked.flag()?);
                let found = self.build(number, &asked.list(Answer::number)?, afresh);
                reply(|r| {
                    r.flag(self.built.is_some());
                    r.list(&found, |r, d| {
                        r.text(d.file.as_deref().unwrap_or_default());
                        r.flag(d.is_error());
                        r.text(&report::lines(std::slice::from_ref(d), false));
                    });
                })
            }
            "run" => {
                let live = asked.list(Answer::number)?.pop();
                let before = asked.list(Answer::number)?.pop();
                outcome(self.run(live, before), put_ran)
            }
            "clear" => outcome(self.session.clear(), |_, ()| ()),
            "commit" => {
                self.commit(asked.flag()?);
                Vec::new()
            }
            "recording" => reply(|r| r.flag(self.session.recording())),
            "filled" => {
                let filled = self.session.take_journal_notice();
                reply(|r| r.flag(filled))
            }
            "load" => outcome(self.load(), |r, (shown, stops)| {
                r.text(&shown);
                r.flag(stops);
            }),
            "line" => {
                let number = asked.number()?;
                let (ask, line) = (ask_of(asked.text()?)?, asked.text()?);
                let offset = asked.number()?;
                let failed = asked.list(Answer::number)?;
                let answer = self.ask(number, &failed, line, ask, offset);
                outcome(Ok(answer), Job::bytes)
            }
            "text" => {
                let module = asked.text()?;
                let file = self.asked.as_ref().and_then(|ran| ran.file(module));
                reply(|r| r.maybe(file.map(|(_, text)| &**text)))
            }
            "print" => {
                print!("{}", asked.text()?);
                Vec::new()
            }
            "report" => {
                let _ = write!(self.diags, "{}", asked.text()?);
                Vec::new()
            }
            _ => return Err(format!("no answer to `{kind}`")),
        })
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

    /// Builds the program of input `number`: every input that the rules keep,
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

    /// Loads the session's scope from disk again, so that edited package files
    /// are read anew. What it reports, and whether an error among that stops
    /// it: a package whose manifest is broken leaves the session as it was.
    fn load(&mut self) -> Result<(String, bool), String> {
        let mut program = disk::load_session(&self.cwd)?;
        let shown = report::lines(&program.problems, false);
        if program.problems.iter().any(report::Diag::is_error) {
            return Ok((shown, true));
        }
        for (n, text) in &self.inputs {
            (program.sources).add_synthetic(&hd_project::repl_file(*n), text);
        }
        self.program = program;
        self.reuse = hd_driver::Reuse::default();
        Ok((shown, false))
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

/// What a run did, as the rules read it.
fn put_ran(r: &mut Job, ran: Ran) {
    r.number(ran.kept.len());
    for list in [&ran.skipped, &ran.dropped] {
        r.list(list, |r, n| r.number(*n as usize));
    }
    r.text(ran.reason.as_deref().unwrap_or_default());
    r.list(ran.live, |r, (outcome, end)| {
        r.text(match end {
            End::Exit(0) => "joined",
            End::Stopped => "stopped",
            End::Cancelled => "cancelled",
            End::Exit(_) | End::Trapped | End::Failed => "failed",
        });
        match outcome {
            RunEnd::Internal(why) => r.text(&why),
            _ => r.text(""),
        }
    });
}

#[cfg(all(test, feature = "wasmtime"))]
#[path = "repl_tests.rs"]
mod tests;

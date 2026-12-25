//! The REPL (spec `cli.repl.*`, docs/compiler/live-execution.md): `hd` with no
//! arguments on a terminal (`cli.repl.open.terminal`). It runs on wasmtime
//! for terminal input; scripted sessions also run on Node.
//!
//! Two threads share the work. The main thread reads inputs at the prompt
//! ([`Lines`]: rustyline on a terminal, a script in tests) and waits while
//! an input runs; Ctrl-C then interrupts the input through its session's
//! [`SessionStopper`]: an input that computes is stopped (`cli.repl.stop`), and
//! one that waits on the host is cancelled at once, running its `defer`
//! suites (`cli.repl.cancel`). The session picks which by the input's
//! state. The session thread, with the stack a guest needs, owns the
//! [`ReplSession`].
//!
//! Each input `N` builds as `repl#N` with `Goal::ReplInput`, importing
//! completed inputs through the driver's initialized session ABI. Its
//! runtime runs only that input. Completed outcomes commit the compiler's
//! new ABI; stopped or cancelled inputs commit neither code nor bindings.
//! The runtime checkpoints completed state when its active call record
//! exceeds the threshold, retaining historical results for `:reload`.
//! An input that ends with status 0 joins the session.
//! One that fails to build adds nothing, nor does one that was stopped or
//! cancelled, which the next rebuild skips and reports
//! (`cli.repl.rebuild.stopped`). One that panicked or ended with another
//! status stays in the session's program, so the next rebuild repeats its
//! changes to earlier values (`cli.repl.panic.mutations`), but no later
//! input sees what it declared (`cli.repl.panic.binding`,
//! `cli.repl.panic.declarations`; `hd_driver::Packages::failed_inputs`).
//!
//! `:reload` reads the session's scope from disk again and rebuilds the
//! session over it: the inputs that still build and replay are kept; the
//! REPL reports each stopped input the rebuild skipped and the first
//! input it dropped.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Instant;

use crate::engine::{EngineKind, HostIo, Ran, ReplSession, SessionStopper};
use hd_driver::{EngineTarget, Goal, Host, OptLevel};
use hd_run::RunEnd;
use hd_run::journal::End;

use crate::{HD_FAILURE, Wall, disk, report};

#[cfg(feature = "wasmtime")]
mod highlight;
#[cfg(feature = "wasmtime")]
mod lsp;

// Scripted sessions do not offer completion in a build without an editor.
#[cfg(not(feature = "wasmtime"))]
mod lsp {
    #[derive(Clone, Default)]
    pub(crate) struct ReplAnalysis {
        _private: (),
    }
    // Match the optional editor interface; scripts have no completion state.
    #[allow(clippy::unused_self)]
    impl ReplAnalysis {
        pub(crate) fn start(&self, _cwd: std::path::PathBuf, _target: hd_driver::EngineTarget) {}
        pub(crate) fn add_input(
            &self,
            _number: u32,
            _text: &str,
            _joined: bool,
            _added: Option<&hd_driver::Session>,
        ) {
        }
        pub(crate) fn read_input(&self, _number: u32) {}
        pub(crate) fn drop_input(&self, _number: u32) {}
        pub(crate) fn rebuilt(&self, _metadata: &hd_driver::Session) {}
        pub(crate) fn reload(&self) {}
    }
}

/// The prompt of an input's first line, and of each line that continues it.
const PROMPT: &str = "hd> ";
const CONTINUE: &str = "... ";

/// One indentation level, which a continuation line after a block header
/// starts with.
const INDENT: &str = "    ";

const HELP: &str = "\
Type a declaration, a statement or an expression; an expression shows its value and type.
An input continues while it is incomplete, after a `:` header or an open bracket;
an empty line ends it.
  :help         this text
  :doc EXPR     show the final name’s signature and documentation without running EXPR
  :reload       read the package's files again and rebuild the session over them
  :quit, :q     end the session (also Ctrl-D at an empty prompt)
Ctrl-C clears the line, or stops the input that runs.
";

/// Said once, after the input in which the session's journal of host
/// calls passed its cap (`docs/compiler/live-execution.md` §4.6):
/// recording stopped, and every input replays the journal, so the session
/// can run no further input.
const JOURNAL_FULL: &str =
    "note: the session's record of host calls is full, so this session can run no further input";

/// Why an input cannot run once the journal is full.
const NO_JOURNAL: &str =
    "error: the session's record of host calls is full, so it cannot run another input";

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

/// What the prompt hands the session thread.
enum Request {
    /// An input's text, its lines joined.
    Input(String),
    /// Look up the final name without submitting an input.
    Doc(String),
    /// `:reload`: the package's files changed on disk.
    Reload,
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
    /// The analysis Tab completes from, which the session keeps up to date.
    fn analysis(&self) -> lsp::ReplAnalysis {
        lsp::ReplAnalysis::default()
    }
}

/// The terminal's line editor, with the session's history in memory, and
/// where warnings go while it reads a line: its external printer, which
/// prints above the prompt and draws the line again (`cli.repl.warnings`).
/// `None` when the terminal has no external printer; a warning then waits
/// for the line to be read.
#[cfg(feature = "wasmtime")]
struct Editor {
    editor: rustyline::Editor<highlight::Helper, rustyline::history::DefaultHistory>,
    printer: Option<std::sync::mpsc::Sender<String>>,
}

#[cfg(feature = "wasmtime")]
impl Editor {
    fn new(
        mut editor: rustyline::Editor<highlight::Helper, rustyline::history::DefaultHistory>,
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

    fn analysis(&self) -> lsp::ReplAnalysis {
        self.editor
            .helper()
            .map_or_default(highlight::Helper::analysis)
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
    editor.set_helper(Some(highlight::Helper::new(highlight::color_enabled())));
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
    let analysis = lines.analysis();
    let cwd = cwd.to_path_buf();
    let (send_input, inputs) = mpsc::channel::<Request>();
    let (send_done, done) = mpsc::channel::<()>();
    let (send_start, started) = mpsc::channel::<Result<SessionStopper, String>>();
    let thread = std::thread::Builder::new()
        .name("hd-repl".into())
        .stack_size(kind.worker_stack(OptLevel::Dev).unwrap_or(8 * 1024 * 1024))
        .spawn(move || {
            serve(
                kind,
                cwd,
                program,
                bounds,
                streams,
                analysis,
                &send_start,
                &inputs,
                &send_done,
            );
        })
        .map_err(|e| format!("the session thread: {e}"))?;
    let stopper = started
        .recv()
        .map_err(|_| "the session thread ended".to_owned())??;
    on_start(stopper);
    let mut result = Ok(());
    while let Some(request) = read_input(lines) {
        if send_input.send(request).is_err() || done.recv().is_err() {
            result = Err("the session ended".to_owned());
            break;
        }
        // The input's output that ends without a line ending shows before
        // the next prompt.
        let _ = std::io::stdout().flush();
    }
    drop(send_input);
    let _ = thread.join();
    result
}

/// Reads the next input to run, its lines joined, or `:reload`. An empty
/// input and the other commands are handled here. `None` ends the session.
fn read_input(lines: &mut dyn Lines) -> Option<Request> {
    loop {
        let first = match lines.read(PROMPT, "") {
            Line::Text(text) => text,
            #[cfg(feature = "wasmtime")]
            Line::Interrupted => continue,
            Line::Eof => return None,
        };
        if first.trim().is_empty() {
            continue;
        }
        lines.remember(&first);
        match first.trim() {
            ":quit" | ":q" | ":exit" => return None,
            ":help" => {
                print!("{HELP}");
                continue;
            }
            ":reload" => return Some(Request::Reload),
            command if command.split_whitespace().next() == Some(":doc") => {
                return Some(Request::Doc(command[4..].trim().to_owned()));
            }
            _ => {}
        }
        let mut text = first;
        text.push('\n');
        // Whether the input ended, or Ctrl-C dropped it.
        let ended = loop {
            if is_complete(&text) {
                break true;
            }
            let initial = continuation_indent(&text);
            match lines.read(CONTINUE, &initial) {
                Line::Text(line) if line.trim().is_empty() => break true,
                Line::Text(line) => {
                    lines.remember(&line);
                    text.push_str(&line);
                    text.push('\n');
                }
                #[cfg(feature = "wasmtime")]
                Line::Interrupted => break false,
                Line::Eof => return None,
            }
        };
        if ended {
            return Some(Request::Input(text));
        }
    }
}

/// Whether `text`, an input's lines so far, is a whole input: the parser
/// does not stop at its end inside a bracket, a `"""` string or a
/// statement (a block header waiting for its block, `1 +`), and its last
/// line is not inside an indented block, which an empty line ends.
fn is_complete(text: &str) -> bool {
    let end = text.trim_end().len();
    let parse = hd_syntax::parse(text.as_bytes());
    let stops_inside = parse.diagnostics.iter().any(|d| {
        let lo = d.primary.lo as usize;
        match d.code {
            hd_diag::Code::UnclosedDelimiter => true,
            hd_diag::Code::UnterminatedString => {
                let literal = text.get(lo..).unwrap_or_default();
                literal
                    .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                    .starts_with("\"\"\"")
            }
            _ => d.severity == hd_diag::Severity::Error && lo >= end,
        }
    });
    !stops_inside && !ends_in_block(text, &parse.tokens)
}

/// Whether the last line of `text` is a line of an indented block: the
/// logical line it belongs to starts indented, outside every bracket and
/// string. Such an input may go on with more lines of the block, so an
/// empty line ends it.
fn ends_in_block(text: &str, tokens: &hd_syntax::TokenBuf) -> bool {
    let body = text.trim_end_matches('\n');
    let last = body.rfind('\n').map_or(0, |i| i + 1);
    // The bracket depth at `offset`, from the tokens before it.
    let depth_at = |offset: usize| -> i64 {
        tokens
            .kind
            .iter()
            .zip(&tokens.start)
            .take_while(|(_, at)| (**at as usize) < offset)
            .map(|(kind, _)| i64::from(kind.opens()) - i64::from(kind.closes()))
            .sum()
    };
    let starts_logical = |line: usize| {
        let at = tokens.line_start[line] as usize;
        tokens.line_flags[line].0 & hd_syntax::LineFlags::CONTINUES_STRING == 0 && depth_at(at) <= 0
    };
    let Some(last_line) = tokens.line_start.iter().rposition(|&s| s as usize <= last) else {
        return false;
    };
    let first = (0..=last_line)
        .rev()
        .find(|&l| starts_logical(l))
        .unwrap_or(0);
    let at = tokens.line_start[first] as usize;
    body.get(at..)
        .is_some_and(|line| line.starts_with([' ', '\t']))
}

/// The indentation a continuation line starts with: the last line's, one
/// level deeper after a line that ends in `:`.
fn continuation_indent(text: &str) -> String {
    let last = text
        .trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .unwrap_or("");
    let body = last.trim_start();
    let mut indent = last[..last.len() - body.len()].to_owned();
    if body.trim_end().ends_with(':') {
        indent.push_str(INDENT);
    }
    indent
}

/// The session thread: starts the session, then builds and runs each
/// input that arrives, answering on `done` after each.
fn serve(
    kind: EngineKind,
    cwd: PathBuf,
    program: disk::Program,
    bounds: Bounds,
    streams: Streams,
    analysis: lsp::ReplAnalysis,
    started: &mpsc::Sender<Result<SessionStopper, String>>,
    inputs: &mpsc::Receiver<Request>,
    done: &mpsc::Sender<()>,
) {
    let Streams { io, mut diags } = streams;
    // Before the engine, so its inputs reuse earlier runs' functions.
    #[cfg(feature = "wasmtime")]
    let _code = crate::engine::code_cache();
    let session = ReplSession::new(kind, io, &cwd);
    let session = match session {
        Ok(mut session) => {
            session.set_journal_cap(bounds.journal_cap);
            let _ = started.send(Ok(session.stopper()));
            session
        }
        Err(e) => {
            let _ = started.send(Err(e));
            return;
        }
    };
    let mut repl = Repl::new(session, cwd, program, analysis);
    for request in inputs {
        match request {
            Request::Input(text) => repl.input(&text, &mut *diags),
            Request::Reload => repl.reload(&mut *diags),
            Request::Doc(expr) => match repl.doc(&expr) {
                Ok(Some(text)) => println!("{text}"),
                Ok(None) => println!("no documentation for {expr}"),
                Err(message) => {
                    let _ = writeln!(diags, "{message}");
                }
            },
        }
        let _ = diags.flush();
        if done.send(()).is_err() {
            return;
        }
    }
}

/// The text of each kept input, by number.
fn sources(inputs: &BTreeMap<u32, String>) -> Vec<(u32, &str)> {
    inputs.iter().map(|(n, kept)| (*n, kept.as_str())).collect()
}

/// A session: the engine's session, which holds the journal, and the
/// sources of the inputs it keeps.
struct Repl {
    session: ReplSession,
    /// Where the session started, which `:reload` loads its scope from.
    cwd: PathBuf,
    program: disk::Program,
    compiler: Compiler,
    /// Source/check entries and initialized code ABI of completed inputs.
    metadata: hd_driver::Session,
    /// The number of the last input read (`repl#N`).
    next: u32,
    /// The inputs the session keeps, by number; each one's file is among
    /// `program`'s sources.
    inputs: BTreeMap<u32, String>,
    /// Failed input numbers in session order. A hover needs only these
    /// exclusions, so it never walks the whole history to find them.
    failed: std::collections::BTreeSet<u32>,
    /// What Tab completes from: the kept inputs and the session's entries.
    analysis: lsp::ReplAnalysis,
    /// The documentation's stage, for `:doc`.
    docs: RefCell<Option<hd_lsp::documentation::Stage>>,
}

/// The pipeline of every module a session builds (`crates/hd_opt/DESIGN.md` (optimization pipelines) §5): the
/// REPL runs unoptimized, on the default backend.
#[cfg(all(test, feature = "wasmtime"))]
pub(crate) const PIPELINE: crate::Pipeline =
    crate::Pipeline::of(crate::engine::EngineKind::Wasmtime, false);

/// Reuse validated non-input interfaces until the session reloads.
struct Compiler {
    store: crate::work::Store,
    analysis: hd_lsp::Session,
}

impl Compiler {
    fn new() -> Self {
        Self {
            store: crate::disk_store(),
            analysis: hd_lsp::Session::default(),
        }
    }
}

/// Builds the session program: every input among `program`'s sources up
/// to `number` as one module, the `failed` ones hidden from later inputs
/// (`hd_driver::Packages::failed_inputs`). The diagnostics, named
/// `repl#N:LINE:COL`, are those of input `number` and every error.
/// Builds input `number` over `metadata`, with the inputs from `from` on:
/// a session's next input is its own `from`, as `metadata` holds the
/// earlier ones; a rebuild over an empty session builds them all from 1.
fn build_session(
    program: &disk::Program,
    compiler: &Compiler,
    failed: &[u32],
    from: u32,
    number: u32,
    target: EngineTarget,
    metadata: &hd_driver::Session,
) -> (
    Option<Vec<u8>>,
    Option<hd_driver::Session>,
    Vec<report::Diag>,
) {
    let clock = Wall(Instant::now());
    let host = Host {
        std: program.std,
        render_tir: &[],
        sources: &program.sources,
        store: &compiler.store,
        clock: &clock,
        executor: crate::executor(),
    };
    let packages = hd_driver::Packages {
        target,
        level: OptLevel::Dev,
        session: Some(metadata),
        reuse: Some(compiler.analysis.reuse()),
        inputs_from: Some(from),
        failed_inputs: failed,
        ..program.packages()
    };
    let goal = Goal::ReplInput { input: number };
    let out = hd_driver::build_packages(&host, &program.package, &packages, &goal);
    crate::note_built(&out);
    let file = hd_project::repl_file(number);
    let mut found = hd_driver::diagnostics::for_input(report::from_output(&out, None), &file);
    report::relocate(&mut found, |f| program.sources.display(f));
    if found.iter().any(report::Diag::is_error) {
        return (None, None, found);
    }
    if out.wasm.is_none() {
        found.push(report::Diag::error(None, "no Wasm produced").at(&file, None));
    }
    (out.wasm, out.session_added, found)
}

impl Repl {
    fn new(
        session: impl Into<ReplSession>,
        cwd: PathBuf,
        program: disk::Program,
        analysis: lsp::ReplAnalysis,
    ) -> Repl {
        let repl = Repl {
            session: session.into(),
            cwd,
            program,
            compiler: Compiler::new(),
            metadata: hd_driver::Session::linked(),
            next: 0,
            inputs: BTreeMap::new(),
            failed: std::collections::BTreeSet::new(),
            analysis,
            docs: RefCell::new(Some(crate::doc_stage::Documentation::default().entries())),
        };
        let target = repl.session.kind().target();
        repl.analysis.start(repl.cwd.clone(), target);
        repl
    }

    /// Cost: one lex of the expression and at most one hover query. The
    /// overlay holds just the query. Collecting exclusions costs O(failed inputs).
    fn doc(&self, expr: &str) -> Result<Option<String>, String> {
        let tokens = hd_syntax::lex(expr.as_bytes()).tokens;
        let Some(index) = tokens
            .kind
            .iter()
            .rposition(|k| *k == hd_syntax::TokenKind::Ident)
        else {
            return Ok(None);
        };
        let number = self.next + 1;
        let file = hd_project::repl_file(number);
        let clock = Wall(Instant::now());
        let failed = self.failed();
        let project = hd_lsp::Project {
            host: Host {
                std: self.program.std,
                render_tir: &[],
                sources: &self.program.sources,
                store: &self.compiler.store,
                clock: &clock,
                executor: crate::executor(),
            },
            package: &self.program.package,
            packages: hd_driver::Packages {
                target: self.session.kind().target(),
                level: OptLevel::Dev,
                session: Some(&self.metadata),
                inputs_from: Some(number),
                failed_inputs: &failed,
                ..self.program.packages()
            },
            problems: Vec::new(),
            path_of: &|_| None,
        };
        let found = hd_lsp::analysis::resolve(
            &self.compiler.analysis,
            project,
            &[(&file, expr)],
            &file,
            tokens.start[index],
        )?;
        let mut docs = self.docs.borrow_mut();
        found
            .map(|found| hd_lsp::handlers::hover::markdown(&found, &mut docs))
            .transpose()
    }

    /// The kept inputs that did not end with status 0.
    fn failed(&self) -> Vec<u32> {
        self.failed.iter().copied().collect()
    }

    /// Forgets input `n`: its text, its file and what Tab sees of it.
    fn forget(&mut self, n: u32) {
        self.inputs.remove(&n);
        self.failed.remove(&n);
        self.analysis.drop_input(n);
        self.program
            .sources
            .remove_synthetic(&hd_project::repl_file(n));
    }

    /// Builds `text` as the next input with the kept ones and runs it.
    /// Its diagnostics, named `repl#N:LINE:COL`, go to `diags`; the guest's
    /// output and a panic report go to the session's streams.
    fn input(&mut self, text: &str, diags: &mut dyn Write) {
        self.next += 1;
        let number = self.next;
        self.analysis.read_input(number);
        let file = hd_project::repl_file(number);
        if !self.session.recording() {
            let _ = writeln!(diags, "{NO_JOURNAL}");
            return;
        }
        self.program.sources.add_synthetic(&file, text);
        let target = self.session.kind().target();
        let (wasm, added, found) = build_session(
            &self.program,
            &self.compiler,
            &self.failed(),
            number,
            number,
            target,
            &self.metadata,
        );
        for d in &found {
            let _ = writeln!(diags, "{}", d.text());
        }
        let Some(wasm) = wasm else {
            self.program.sources.remove_synthetic(&file);
            return;
        };
        let mut sources = sources(&self.inputs);
        sources.push((number, text));
        let ran = self.session.run(&wasm, &sources, Some(number));
        if self.session.take_journal_notice() {
            let _ = writeln!(diags, "{JOURNAL_FULL}");
        }
        let ran = match ran {
            Ok(ran) => ran,
            Err(e) => {
                let _ = writeln!(diags, "error: {file}: {e}");
                self.program.sources.remove_synthetic(&file);
                return;
            }
        };
        self.report(&ran, &[], diags);
        let Some((outcome, end)) = ran.live else {
            self.program.sources.remove_synthetic(&file);
            return;
        };
        if let RunEnd::Internal(e) = outcome {
            let _ = writeln!(diags, "error: {file}: {e}");
        }
        match end {
            // A stopped input ended partway, so no rebuild repeats it
            // (`cli.repl.rebuild.stopped`): the next input's skips it.
            End::Stopped | End::Cancelled => {
                let how = if end == End::Stopped {
                    "stopped"
                } else {
                    "cancelled"
                };
                let _ = writeln!(
                    diags,
                    "note: {file} was {how}, so the next rebuild skips it; its changes are not restored"
                );
                self.program.sources.remove_synthetic(&file);
            }
            end => {
                let joined = end == End::Exit(0);
                self.analysis
                    .add_input(number, text, joined, added.as_ref());
                if let Some(added) = added {
                    self.metadata.add(added);
                }
                let text = text.to_owned();
                self.inputs.insert(number, text);
                if !joined {
                    self.failed.insert(number);
                }
            }
        }
    }

    /// Reports what a run of the session's program dropped
    /// (`cli.repl.rebuild.prefix`), with `diagnostics`, those of the first
    /// dropped input when it no longer builds, and forgets those inputs.
    /// The inputs it skipped were reported when they were stopped
    /// (`cli.repl.rebuild.stopped`).
    fn report(&mut self, ran: &Ran, diagnostics: &[report::Diag], diags: &mut dyn Write) {
        // Inputs this session forgot already, which a rebuild left out,
        // are dropped from the journal now, unreported.
        let fresh = ran
            .dropped
            .first()
            .is_some_and(|n| self.inputs.contains_key(n));
        if let (true, Some(first), Some(reason)) = (fresh, ran.dropped.first(), &ran.reason) {
            let file = hd_project::repl_file(*first);
            if diagnostics.is_empty() {
                let _ = writeln!(diags, "error: {file} does not replay: {reason}");
            } else {
                for d in diagnostics {
                    let _ = writeln!(diags, "{}", d.text());
                }
            }
            let later = ran.dropped.len() - 1;
            let _ = writeln!(
                diags,
                "note: the rebuild dropped {file} and the {later} input{} after it",
                if later == 1 { "" } else { "s" }
            );
        }
        for n in ran.skipped.iter().chain(&ran.dropped) {
            self.forget(*n);
        }
    }
}

impl Repl {
    /// `:reload`: loads the session's scope from disk again, so edited
    /// package files are read anew, and rebuilds the session over it from
    /// its journal (`cli.repl.rebuild`). It reports each stopped input the
    /// rebuild skipped (`.stopped`) and the first input it dropped
    /// (`.prefix`). A session whose journal is full, or a package whose
    /// manifest is broken, is left as it was.
    fn reload(&mut self, diags: &mut dyn Write) {
        if !self.session.recording() {
            let _ = writeln!(
                diags,
                "error: the session's record of host calls is full, so it cannot be rebuilt"
            );
            return;
        }
        let mut program = match disk::load_session(&self.cwd) {
            Ok(program) => program,
            Err(e) => {
                let _ = writeln!(diags, "error: {e}");
                return;
            }
        };
        for d in &program.problems {
            let _ = writeln!(diags, "{}", d.text());
        }
        if program.problems.iter().any(report::Diag::is_error) {
            return;
        }
        for (n, kept) in &self.inputs {
            program
                .sources
                .add_synthetic(&hd_project::repl_file(*n), kept);
        }
        self.program = program;
        self.compiler.analysis = hd_lsp::Session::default();
        self.analysis.reload();
        self.rebuild(diags);
    }

    /// Rebuilds the session over `self.program` from its journal
    /// (`cli.repl.rebuild`): builds the kept inputs, leaving out the first
    /// one that no longer builds and every later one (`.prefix`), then
    /// runs the program with no new input. It reports what it skipped and
    /// dropped, and counts the inputs it replayed.
    fn rebuild(&mut self, diags: &mut dyn Write) {
        let target = self.session.kind().target();
        // The first input that no longer builds, and its diagnostics.
        let mut cut: Option<(u32, Vec<report::Diag>)> = None;
        let before = |cut: &Option<(u32, Vec<report::Diag>)>, n: u32| {
            cut.as_ref().is_none_or(|(first, _)| n < *first)
        };
        let start = hd_driver::Session::linked();
        let (wasm, added) = loop {
            let Some(last) = self.inputs.keys().copied().rev().find(|n| before(&cut, *n)) else {
                break (None, None);
            };
            let failed: Vec<u32> = self
                .failed()
                .into_iter()
                .filter(|n| before(&cut, *n))
                .collect();
            let (wasm, added, found) = build_session(
                &self.program,
                &self.compiler,
                &failed,
                1,
                last,
                target,
                &start,
            );
            if let Some(wasm) = wasm {
                break (Some(wasm), added);
            }
            // The first input with an error no longer builds; the inputs
            // before it do not see the ones after it.
            let in_input = |d: &report::Diag, n: u32| {
                let file = hd_project::repl_file(n);
                d.file.as_deref().is_some_and(|f| f.starts_with(&file))
            };
            let first = self
                .inputs
                .keys()
                .copied()
                .filter(|n| before(&cut, *n))
                .find(|n| found.iter().any(|d| d.is_error() && in_input(d, *n)))
                .unwrap_or(last);
            for n in self.inputs.keys().filter(|n| **n >= first) {
                self.program
                    .sources
                    .remove_synthetic(&hd_project::repl_file(*n));
            }
            let shown = found.into_iter().filter(|d| in_input(d, first)).collect();
            cut = Some((first, shown));
        };
        let mut ran = Ran {
            kept: Vec::new(),
            skipped: Vec::new(),
            dropped: Vec::new(),
            reason: None,
            live: None,
        };
        if let Some(wasm) = wasm {
            let sources: Vec<(u32, &str)> = sources(&self.inputs)
                .into_iter()
                .filter(|(n, _)| before(&cut, *n))
                .collect();
            match self.session.run(&wasm, &sources, None) {
                Ok(done) => ran = done,
                Err(e) => {
                    let _ = writeln!(diags, "error: the rebuild: {e}");
                    return;
                }
            }
        } else if let Err(error) = self.session.clear() {
            let _ = writeln!(diags, "error: the rebuild: {error}");
            return;
        }
        let mut shown = Vec::new();
        if let Some((first, diagnostics)) = cut
            && ran.dropped.first().is_none_or(|d| *d >= first)
        {
            ran.dropped = self
                .inputs
                .keys()
                .copied()
                .filter(|n| *n >= first)
                .collect();
            ran.reason = Some("it no longer builds".into());
            shown = diagnostics;
        }
        self.report(&ran, &shown, diags);
        if !ran.dropped.is_empty() {
            // The old suffix is no longer in the source program. Recompile
            // exactly the kept prefix before publishing its initialized ABI.
            self.rebuild(diags);
            return;
        }
        self.metadata = hd_driver::Session::linked();
        if let Some(added) = added {
            self.metadata.add(added);
        }
        self.analysis.rebuilt(&self.metadata);
        let kept = ran.kept.len();
        let _ = writeln!(
            diags,
            "reloaded: {kept} input{} replayed",
            if kept == 1 { "" } else { "s" }
        );
    }
}

#[cfg(all(test, feature = "wasmtime"))]
#[path = "repl_tests.rs"]
mod tests;

//! The line editor of the REPL's terminal, which the program `hd` reads its
//! lines with (`selfhost/src/command/prompt.hd` says what each side says). The
//! editor waits inside its own call for what a key press needs, the line in
//! color or what Tab offers, so it runs on a thread of its own.
//!
//! cost: one thread per session, and a message each way per such key.

use std::borrow::Cow;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use hd_base::wire::{Reader, Writer};
use rustyline::completion::Completer;
use rustyline::error::ReadlineError;
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;

/// What reading one line at a prompt gave.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Text(String),
    /// Ctrl-C at the prompt: the input so far is dropped.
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
}

/// Makes the lines of a session, which ask `Keys` at a key press; `true` when
/// they are colored.
pub(crate) type Open = Box<dyn FnOnce(Keys, bool) -> Result<Box<dyn Lines>, String> + Send>;

/// The way of the editor's thread to the program `hd`.
#[derive(Clone)]
pub(crate) struct Keys(Arc<Mutex<Ends>>);

/// What this side says, or why it cannot, and what the program says.
type Ends = (Sender<Result<Vec<u8>, String>>, Receiver<Vec<u8>>);

impl Keys {
    fn say(&self, heard: Result<Vec<u8>, String>) -> Option<()> {
        let ends = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        ends.0.send(heard).ok()
    }

    /// What the program says next; `None` once it has ended.
    fn next(&self) -> Option<Vec<u8>> {
        let ends = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        ends.1.recv().ok()
    }

    /// `line` in color.
    pub(crate) fn painted(&self, line: &str) -> Option<String> {
        let mut say = Writer::default();
        say.u8(4);
        say.str(line);
        self.say(Ok(say.bytes))?;
        let told = self.next()?;
        let mut r = Reader::new(&told);
        (r.u8() == 2).then(|| r.str().to_owned())
    }

    /// Where the word before byte `at` of `line` starts, and what completes
    /// it.
    pub(crate) fn complete(&self, line: &str, at: usize) -> Option<(usize, Vec<String>)> {
        let mut say = Writer::default();
        say.u8(3);
        say.str(line);
        say.u32(u32::try_from(at).ok()?);
        self.say(Ok(say.bytes))?;
        let told = self.next()?;
        let mut r = Reader::new(&told);
        (r.u8() == 1).then(|| {
            let start = r.u32() as usize;
            (start, (0..r.count()).map(|_| r.str().to_owned()).collect())
        })
    }
}

/// The program's end of a session's editor, whose thread the first prompt
/// starts.
#[derive(Default)]
pub(crate) struct Prompt(Mutex<Option<ToEditor>>);

/// Where the editor hears what the program says, and what happened at its keys.
type ToEditor = (Sender<Vec<u8>>, Receiver<Result<Vec<u8>, String>>);

impl Prompt {
    /// Has the editor, which `open` makes, go on with `said`, and gives what
    /// happens at its keys next.
    pub(crate) fn answer(
        &self,
        said: Vec<u8>,
        open: impl FnOnce() -> Open,
    ) -> Result<Vec<u8>, String> {
        let gone = || "the line editor ended".to_owned();
        let mut ends = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if ends.is_none() {
            let (says, heard) = channel();
            let (tells, told) = channel();
            let (keys, open) = (Keys(Arc::new(Mutex::new((says, told)))), open());
            std::thread::Builder::new()
                .name("hd-repl-lines".into())
                // cost: one thread for each session at a terminal.
                .spawn(move || edit(&keys, open))
                .map_err(|e| format!("the terminal: {e}"))?;
            *ends = Some((tells, heard));
        }
        let (tells, heard) = ends.as_ref().ok_or_else(gone)?;
        tells.send(said).map_err(|_| gone())?;
        heard.recv().map_err(|_| gone())?
    }
}

/// The editor's thread: reads a line whenever the program asks for one.
fn edit(keys: &Keys, open: Open) {
    let mut open = Some(open);
    let mut lines: Option<Box<dyn Lines>> = None;
    while let Some(said) = keys.next() {
        let mut r = Reader::new(&said);
        if r.u8() != 0 {
            continue;
        }
        let (prompt, typed, color) = (r.str(), r.str(), r.u8() == 1);
        if let Some(open) = open.take() {
            match open(keys.clone(), color) {
                Ok(opened) => lines = Some(opened),
                Err(why) => {
                    let _ = keys.say(Err(why));
                    return;
                }
            }
        }
        let Some(lines) = &mut lines else { return };
        let mut say = Writer::default();
        match lines.read(prompt, typed) {
            Line::Text(line) => {
                if !line.trim().is_empty() {
                    lines.remember(&line);
                }
                say.u8(0);
                say.str(&line);
            }
            Line::Interrupted => say.u8(1),
            Line::Eof => say.u8(2),
        }
        if keys.say(Ok(say.bytes)).is_none() {
            return;
        }
    }
}

/// The terminal's line editor, with the session's history in memory, and
/// where warnings go while it reads a line: its external printer, which
/// prints above the prompt and draws the line again (`cli.repl.warnings`).
/// `None` when the terminal has no external printer; a warning then waits
/// for the line to be read.
struct Editor {
    editor: rustyline::Editor<Helper, DefaultHistory>,
    printer: Option<Sender<String>>,
}

/// The terminal's lines.
pub(crate) fn editor(keys: Keys, color: bool) -> Result<Box<dyn Lines>, String> {
    let config = rustyline::Config::builder().auto_add_history(false).build();
    let mut editor = rustyline::Editor::with_config(config)
        .map_err(|e: ReadlineError| format!("the terminal: {e}"))?;
    editor.set_helper(Some(Helper { color, keys }));
    let printer = editor.create_external_printer().ok().and_then(|mut out| {
        use rustyline::ExternalPrinter as _;
        // The printer's own thread: a print waits until the editor next
        // polls its input, which a Tab completion still running holds
        // up, so the completion never waits on it.
        let (to, lines) = channel::<String>();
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
    Ok(Box::new(Editor { editor, printer }))
}

impl Lines for Editor {
    fn read(&mut self, prompt: &str, initial: &str) -> Line {
        // Without a printer, a warning waits for the read: printed now it
        // would land inside the line.
        let (held, waiting) = channel();
        crate::route_warnings(Some(self.printer.clone().unwrap_or(held)));
        let line = match self.editor.readline_with_initial(prompt, (initial, "")) {
            Ok(text) => Line::Text(text),
            Err(ReadlineError::Interrupted) => Line::Interrupted,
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
}

/// What the editor asks for at a key press.
struct Helper {
    color: bool,
    keys: Keys,
}

impl rustyline::Helper for Helper {}
impl Completer for Helper {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &rustyline::Context<'_>,
    ) -> rustyline::Result<(usize, Vec<String>)> {
        Ok(self
            .keys
            .complete(line, pos)
            .unwrap_or_else(|| (pos, Vec::new())))
    }
}
impl Hinter for Helper {
    type Hint = String;
}
impl Validator for Helper {}

impl Highlighter for Helper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        let painted = self.color.then(|| self.keys.painted(line)).flatten();
        painted.map_or(Cow::Borrowed(line), Cow::Owned)
    }

    /// Typing and deleting change colors, so each such key redraws the
    /// line; moving the cursor does not.
    fn highlight_char(&self, _line: &str, _pos: usize, kind: CmdKind) -> bool {
        self.color && kind != CmdKind::MoveCursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_changes_no_text_colors_nothing_again() {
        let helper = |color| Helper {
            color,
            keys: Keys(Arc::new(Mutex::new((channel().0, channel().1)))),
        };
        let on = helper(true);
        assert!(on.highlight_char("x", 0, CmdKind::Other));
        assert!(!on.highlight_char("x", 0, CmdKind::MoveCursor));
        assert!(!helper(false).highlight_char("x", 0, CmdKind::Other));
    }
}

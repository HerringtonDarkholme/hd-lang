//! What the REPL's line editor asks for at a key press: the line in color, and
//! what Tab offers. The rules' program answers both
//! (`selfhost/src/lsp/repl.hd`).

use std::borrow::Cow;
use std::io::IsTerminal;

use rustyline::completion::Completer;
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::Hinter;
use rustyline::validate::Validator;

use super::Rules;

/// Whether the REPL colours its input line: standard output is a terminal
/// and `NO_COLOR` is not set.
pub(crate) fn color_enabled() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

/// The rustyline helper: colours the input line when `color` is set, and
/// completes names. Before the session starts it does neither.
pub(crate) struct Helper {
    color: bool,
    pub(super) rules: Option<Rules>,
}

impl Helper {
    pub(crate) fn new(color: bool) -> Self {
        Self { color, rules: None }
    }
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
        let found = self.rules.as_ref().map(|rules| rules.complete(line, pos));
        // The next job says why the rules failed.
        Ok(found.and_then(Result::ok).unwrap_or((pos, Vec::new())))
    }
}
impl Hinter for Helper {
    type Hint = String;
}
impl Validator for Helper {}

impl Highlighter for Helper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        let rules = self.rules.as_ref().filter(|_| self.color);
        match rules.map(|rules| rules.painted(line)) {
            Some(Ok(painted)) => Cow::Owned(painted),
            _ => Cow::Borrowed(line),
        }
    }

    /// Typing and deleting change colours, so each such key redraws the
    /// line; moving the cursor does not.
    fn highlight_char(&self, _line: &str, _pos: usize, kind: CmdKind) -> bool {
        self.color && kind != CmdKind::MoveCursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_changes_no_text_colours_nothing_again() {
        let on = Helper::new(true);
        assert!(on.highlight_char("x", 0, CmdKind::Other));
        assert!(!on.highlight_char("x", 0, CmdKind::MoveCursor));
        assert!(!Helper::new(false).highlight_char("x", 0, CmdKind::Other));
    }
}

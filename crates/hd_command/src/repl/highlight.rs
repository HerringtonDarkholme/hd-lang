//! Syntax colour for the line being edited at the REPL prompt. The token
//! classes and their ANSI colours are those of the website highlighter
//! (`website/src/highlight.ts`), except that operators stay uncoloured.
//! Colouring only wraps spans of the line in SGR sequences, which take no
//! terminal columns, so the visible text and the cursor position are those
//! of the original line. The classes come from `hd_syntax::highlight`.

use std::borrow::Cow;
use std::io::IsTerminal;

use hd_syntax::highlight::{Class, spans};

use super::lsp::ReplAnalysis;
use rustyline::completion::Completer;
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::Hinter;
use rustyline::validate::Validator;

/// The SGR parameters of a class's colour.
fn sgr(class: Class) -> &'static str {
    match class {
        Class::Keyword => "35",
        Class::Literal | Class::Number => "33",
        Class::Type => "36",
        Class::Function => "34",
        Class::Str => "32",
        Class::Interpolation => "1;32",
        Class::Comment => "90",
    }
}

/// Whether the REPL colours its input line: standard output is a terminal
/// and `NO_COLOR` is not set.
pub(crate) fn color_enabled() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

/// The rustyline helper: colours the input line when `color` is set, and
/// completes names through the session's analysis.
pub(crate) struct Helper {
    color: bool,
    analysis: ReplAnalysis,
}

impl Helper {
    pub(crate) fn new(color: bool) -> Self {
        Self {
            color,
            analysis: ReplAnalysis::default(),
        }
    }

    /// The analysis the helper completes from, for the session to update.
    pub(crate) fn analysis(&self) -> ReplAnalysis {
        self.analysis.clone()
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
        Ok(self.analysis.complete(line, pos))
    }
}
impl Hinter for Helper {
    type Hint = String;
}
impl Validator for Helper {}

impl Highlighter for Helper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if self.color {
            Cow::Owned(paint(line))
        } else {
            Cow::Borrowed(line)
        }
    }

    /// Typing and deleting change colours, so each such key redraws the
    /// line; moving the cursor does not.
    fn highlight_char(&self, _line: &str, _pos: usize, kind: CmdKind) -> bool {
        self.color && kind != CmdKind::MoveCursor
    }
}

/// `line` with each coloured span wrapped in SGR sequences; the text
/// between them is `line` unchanged.
pub(crate) fn paint(line: &str) -> String {
    #[cfg(test)]
    hd_testkit::install_parser();
    let mut out = String::with_capacity(line.len() + 32);
    let mut at = 0;
    for (lo, hi, class) in spans(line).colored {
        if lo < at || hi <= lo {
            continue;
        }
        out.push_str(&line[at..lo]);
        out.push_str("\x1b[");
        out.push_str(sgr(class));
        out.push('m');
        out.push_str(&line[lo..hi]);
        out.push_str("\x1b[0m");
        at = hi;
    }
    out.push_str(&line[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with SGR sequences removed.
    fn strip(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                for n in chars.by_ref() {
                    if n == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    const LINES: &[&str] = &[
        "let x = 1 + 2",
        "fn greet(name: string) -> string:",
        "    return \"hello ${name}, you are ${age + 1}!\"",
        "s := \"a $name b\"  # a comment",
        "# only a comment",
        "x := 0xff + 1_000 + 250ms + 1.5e3",
        "let s = \"unterminated ${x",
        "let t = \"unterminated",
        "let u = 'c' + '\\n'",
        "let greeting = \"héllo wörld ${名前} ✓\"  # ünïcode",
        "use std.console.{print}",
        "pub use pkg.a as b",
        "@derive(Eq)",
        "struct Point:",
        "    x: f64",
        "    y: f64",
        "",
        "   ",
        "\"\"\"",
        "`fn` + `bad",
        "row := \"${name:<$w} ${n:#x} ${x:>\"",
    ];

    #[test]
    fn colouring_never_changes_the_text() {
        for line in LINES {
            assert_eq!(strip(&paint(line)), *line, "{line:?}");
        }
    }

    #[test]
    fn classes_get_distinct_codes() {
        let line = "let s = \"a\"  # note";
        let painted = paint(line);
        assert!(painted.contains("\x1b[35mlet\x1b[0m"), "{painted:?}");
        assert!(painted.contains("\x1b[32m\"a\"\x1b[0m"), "{painted:?}");
        assert!(painted.contains("\x1b[90m# note\x1b[0m"), "{painted:?}");
        let number = paint("x = 12");
        assert!(number.contains("\x1b[33m12\x1b[0m"), "{number:?}");
        let interp = paint("\"a ${b}\"");
        assert!(interp.contains("\x1b[1;32m${\x1b[0m"), "{interp:?}");
        assert!(interp.contains("\x1b[1;32m}\x1b[0m"), "{interp:?}");
        let spec = paint("\"${n:>8.2}\"");
        assert!(spec.contains("\x1b[1;32m:>8.2\x1b[0m"), "{spec:?}");
        let name = paint("\"a $b c\"");
        assert!(name.contains("\x1b[1;32m$b\x1b[0m"), "{name:?}");
        assert!(paint("Point(1)").starts_with("\x1b[36mPoint"));
        assert!(paint("go(1)").starts_with("\x1b[34mgo"));
        assert!(paint("use std.io").starts_with("\x1b[35muse"));
        assert!(paint("    using guard = open()").contains("\x1b[35musing\x1b[0m"));
        assert!(paint("    using! guard = open!()").contains("\x1b[35musing\x1b[0m!"));
        assert!(!paint("using := 1").starts_with("\x1b[35musing"));
    }

    #[test]
    fn an_unterminated_string_is_coloured_as_a_string() {
        assert!(paint("x = \"abc").ends_with("\x1b[32m\"abc\x1b[0m"));
    }

    #[test]
    fn colour_off_leaves_the_line_unchanged() {
        let helper = Helper::new(false);
        for line in LINES {
            assert!(matches!(helper.highlight(line, 0), Cow::Borrowed(l) if l == *line));
            assert!(!helper.highlight_char(line, 0, CmdKind::Other));
        }
        let on = Helper::new(true);
        assert!(on.highlight_char("x", 0, CmdKind::Other));
        assert!(!on.highlight_char("x", 0, CmdKind::MoveCursor));
        assert_ne!(on.highlight("let x", 0), "let x");
    }
}

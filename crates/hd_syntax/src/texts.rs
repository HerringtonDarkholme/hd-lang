//! What [`crate::lex`], [`modules`] and [`names`] call: the hd program that
//! [`install_lexer`] gave.

use hd_base::{FileId, Span};
use hd_diag::{Code, Diagnostic, Severity};

use crate::Lexed;

/// Lexes a text and does the jobs of [`modules`] and [`names`], or says why
/// it could not.
#[derive(Clone, Copy)]
pub struct Lexer {
    pub lex: fn(&str) -> Result<Lexed, String>,
    pub modules: fn(&[u8], Ask<'_>) -> Result<Vec<u8>, String>,
    pub names: fn(&str) -> Result<Names, String>,
}

/// Answers a request that a job makes.
pub type Ask<'a> = &'a mut dyn FnMut(&[u8]) -> Vec<u8>;

static LEXER: std::sync::OnceLock<Lexer> = std::sync::OnceLock::new();

/// Gives [`lex`] what it calls, for the rest of the process. The first one
/// stays.
pub fn install_lexer(lexer: Lexer) {
    let _ = LEXER.set(lexer);
}

/// The tokens of `source`. A lexer that fails, or none, gives no tokens and
/// a diagnostic that is an internal error saying why.
#[must_use]
pub fn lex(source: &[u8]) -> Lexed {
    // A stage takes text, so what is none is reported here.
    let Ok(text) = core::str::from_utf8(source) else {
        return no_tokens(Diagnostic {
            code: Code::InvalidToken,
            severity: Severity::Error,
            primary: Span {
                file: FileId::from_raw(0),
                lo: 0,
                hi: u32::try_from(source.len()).unwrap_or(u32::MAX),
            },
            message: "source text is not valid UTF-8".to_owned(),
            fixes: Vec::new(),
        });
    };
    installed()
        .and_then(|lexer| (lexer.lex)(text))
        .unwrap_or_else(|why| no_tokens(crate::parse::internal_error(&why)))
}

/// The answer to `job`, about the modules of a build
/// (`selfhost/src/modules/job.hd`), whose requests `ask` answers.
///
/// # Errors
/// The program failed, or none is installed.
pub fn modules(job: &[u8], ask: Ask<'_>) -> Result<Vec<u8>, String> {
    (installed()?.modules)(job, ask)
}

/// The names of a text (`selfhost/src/syntax/names.hd`).
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// Those it reads, each once, and a few more.
    pub read: Vec<String>,
    /// Those its top-level declarations bring in.
    pub top_level: Vec<String>,
    /// The functions and methods it declares.
    pub functions: Vec<String>,
}

/// The names of `text`.
///
/// # Errors
/// The program failed, or none is installed.
pub fn names(text: &str) -> Result<Names, String> {
    (installed()?.names)(text)
}

fn no_tokens(why: Diagnostic) -> Lexed {
    Lexed {
        diagnostics: vec![why],
        ..Lexed::default()
    }
}

fn installed() -> Result<&'static Lexer, String> {
    LEXER
        .get()
        .ok_or_else(|| "no lexer is installed".to_owned())
}

//! What [`crate::lex`] and [`crate::highlight`] call: the hd program that
//! [`install_lexer`] gave, or for the tokens the Rust lexer in a build that
//! has it (`rust-syntax`).

use crate::Lexed;
use crate::highlight::Spans;

/// Lexes a text and highlights a line, or says why it could not.
#[derive(Clone, Copy)]
pub struct Lexer {
    pub lex: fn(&str) -> Result<Lexed, String>,
    pub highlight: fn(&str) -> Result<Spans, String>,
}

static LEXER: std::sync::OnceLock<Lexer> = std::sync::OnceLock::new();

/// Gives [`lex`] and [`crate::highlight`] what they call, for the rest of
/// the process. The first one stays. A build with the Rust lexer takes only
/// the highlighter.
pub fn install_lexer(lexer: Lexer) {
    let _ = LEXER.set(lexer);
}

/// The tokens of `source`. A lexer that fails, or none, gives no tokens and
/// a diagnostic that is an internal error saying why.
#[must_use]
pub fn lex(source: &[u8]) -> Lexed {
    #[cfg(feature = "rust-syntax")]
    {
        crate::rust_lex(source)
    }
    #[cfg(not(feature = "rust-syntax"))]
    {
        let lexed = core::str::from_utf8(source)
            .map_err(|why| format!("the text to lex is not UTF-8: {why}"))
            .and_then(|text| (installed()?.lex)(text));
        lexed.unwrap_or_else(|why| Lexed {
            diagnostics: vec![crate::parse::internal_error(&why)],
            ..Lexed::default()
        })
    }
}

pub(crate) fn installed() -> Result<&'static Lexer, String> {
    LEXER
        .get()
        .ok_or_else(|| "no lexer is installed".to_owned())
}

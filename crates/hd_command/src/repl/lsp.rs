//! The REPL's completion and hover through the language server's analysis
//! (`hd_lsp`, issue #3265, DESIGN.md part 2), in process: the session's package with
//! the line being edited as one more open document after its inputs, so a
//! name completes from what the checker sees, as an editor's does. It
//! replaces `complete.rs`'s own name lists.
#![allow(
    dead_code,
    unused_variables,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use hd_lsp::analysis::Session;

/// The REPL's analysis: one session over the REPL's package, kept across
/// keystrokes and inputs.
pub(crate) struct ReplAnalysis {
    session: Session,
}

impl ReplAnalysis {
    /// An analysis of the package around `cwd`, or of std alone outside one
    /// (`cli.repl.outside`).
    pub(crate) fn new(cwd: &std::path::Path) -> Self {
        todo!()
    }

    /// Notes an input that joined the session, which later lines see.
    pub(crate) fn add_input(&mut self, number: u32, text: &str) {
        todo!()
    }

    /// The completions of the word before byte `pos` of `line`: where the
    /// word starts, and the candidates (`handlers::completion`).
    pub(crate) fn complete(&mut self, line: &str, pos: usize) -> (usize, Vec<String>) {
        todo!()
    }

    /// The signature and doc of the name at byte `pos` of `line`
    /// (`handlers::hover`), for `:doc` and the line editor's hint.
    pub(crate) fn hover(&mut self, line: &str, pos: usize) -> Option<String> {
        todo!()
    }
}

//! `textDocument/formatting` (DESIGN.md part 4) through `hd fmt`'s formatter
//! (`hd_fmt::format`): one edit that replaces the whole document, or none
//! when it is formatted already.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::TextEdit;

use crate::text::Encoding;

/// The edits that format `text`; `Err` with the syntax error's message
/// when it does not parse, as `hd fmt` refuses it.
pub fn format(text: &str, encoding: Encoding) -> Result<Vec<TextEdit>, String> {
    todo!()
}

//! `textDocument/formatting` (DESIGN.md part 4) through `hd fmt`'s formatter
//! (`hd_fmt::format`): one edit that replaces the whole document, or none
//! when it is formatted already.

use crate::text::{Encoding, Lines};
use ls_types::{Position, Range, TextEdit};

/// Format only the open buffer, even when its package cannot be loaded.
/// Cost: one formatter pass. Only a changed buffer needs a line index.
pub fn format(text: &str, encoding: Encoding) -> Result<Vec<TextEdit>, String> {
    let new_text = hd_fmt::format(text).map_err(|diagnostics| {
        diagnostics
            .into_iter()
            .next()
            .map_or_else(|| "syntax error".to_owned(), |d| d.message)
    })?;
    if new_text == text {
        return Ok(Vec::new());
    }
    Ok(vec![TextEdit {
        range: Range {
            start: Position::default(),
            end: Lines::new(text).at(text.len(), encoding),
        },
        new_text,
    }])
}

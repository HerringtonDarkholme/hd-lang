//! `textDocument/formatting` (DESIGN.md part 4) through `hd fmt`'s formatter,
//! which the client of this crate gives: one edit that replaces the whole document, or none
//! when it is formatted already.

use crate::text::{Encoding, Lines};
use ls_types::{Position, Range, TextEdit};

/// What `hd fmt` writes for a text, or why it leaves it as it is. The
/// formatter is an hd program, which this crate cannot run.
pub type Formatter = Box<dyn FnMut(&str) -> Result<String, String> + Send>;

/// Format only the open buffer, even when its package cannot be loaded.
/// Cost: one formatter pass. Only a changed buffer needs a line index.
pub fn format(
    formatter: &mut Formatter,
    text: &str,
    encoding: Encoding,
) -> Result<Vec<TextEdit>, String> {
    let new_text = formatter(text)?;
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

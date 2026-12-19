//! Stage 2: `textDocument/hover`. The name at the position resolves through
//! the driver (`Output::reference_at`) to an item, and `hd doc`'s entry for
//! it (`hd_doc::item_entry`) gives the signature and doc comment, as
//! Markdown: the signature in an `hd` code block, then the doc.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::{Hover, Position};

use crate::analysis::Snapshot;

/// The hover of the name at `position` of `file`, or `None` where no name
/// resolves to an item.
#[must_use]
pub fn hover(snapshot: &Snapshot, file: &str, position: Position) -> Option<Hover> {
    todo!()
}

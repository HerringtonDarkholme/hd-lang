//! One item's entry for an editor's hover (`hd_lsp`, issue #3265): the
//! signature and doc comment `hd doc NAME` prints for it, from the
//! module's text alone.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

/// An item's signature and its doc comment's Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemEntry {
    pub signature: String,
    pub doc: String,
}

/// The entry of the item named `item` in a module's `text`, or of a member
/// as `Type.member`; `None` when the module declares no such item. Cost:
/// one parse of the text and a walk of its top level.
#[must_use]
pub fn item_entry(text: &str, item: &str) -> Option<ItemEntry> {
    todo!()
}

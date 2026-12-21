//! One item's entry for an editor's hover (`hd_lsp`, issue #3265): the
//! signature and doc comment `hd doc NAME` prints for it, from the
//! module's text alone.

use crate::items::declared_at;

/// An item's signature and its doc comment's Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemEntry {
    pub signature: String,
    pub doc: String,
}

/// The entry of the declaration at byte `offset` of a module's `text`, as
/// `hd doc` shows it: a member's own line and doc comment, or a top-level
/// item's page entry, its members included; private declarations count.
/// `None` when no declaration holds the offset. Cost: one parse of the
/// text and a walk of its top level.
#[must_use]
pub fn entry_at(text: &str, offset: usize) -> Option<ItemEntry> {
    let parse = hd_syntax::parse(text.as_bytes());
    let (signature, body, marks) = declared_at(text, &parse, offset)?;
    let mut doc = String::new();
    crate::write_marks(&mut doc, &marks, str::to_owned);
    doc.push_str(&body);
    Some(ItemEntry { signature, doc })
}

/// The module's own marks in hover Markdown. One parse of its source.
#[must_use]
pub fn module_notices(text: &str) -> String {
    let parse = hd_syntax::parse(text.as_bytes());
    let marks = crate::items::lifecycle_marks(text, &parse, parse.tree.root());
    let mut out = String::new();
    crate::write_marks(&mut out, &marks, str::to_owned);
    out
}

#[cfg(test)]
mod tests {
    use super::entry_at;

    #[test]
    fn an_item_a_method_and_a_field_have_entries() {
        let text = include_str!("entry/sample.hd");
        let at = |needle: &str| entry_at(text, text.find(needle).unwrap()).unwrap();
        let bump = at("bump");
        assert_eq!(bump.signature, "pub fn bump(n: i32) -> i32");
        assert_eq!(bump.doc.trim(), "Adds one.");
        assert!(at("Point:").signature.starts_with("struct Point"));
        assert_eq!(at("x: i32").signature, "x: i32");
        assert_eq!(at("x: i32").doc.trim(), "Across.");
        let get = at("get");
        assert_eq!(get.signature, "fn get(self) -> i32");
        assert_eq!(get.doc.trim(), "The x.");
        assert_eq!(entry_at(text, 0), None);
    }
}

//! One item's entry for an editor's hover (`hd_lsp`, issue #3265): the
//! signature and doc comment `hd doc NAME` prints for it, from the
//! module's text alone.

use crate::items::items;

/// An item's signature and its doc comment's Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemEntry {
    pub signature: String,
    pub doc: String,
}

/// The entry of the item named `item` in a module's `text`, or of a member
/// as `Type.member`; private items included. `None` when the module
/// declares no such item, or the member has no doc comment, which a page
/// lists in its type's signature instead. Cost: one parse of the text and
/// a walk of its top level.
#[must_use]
pub fn item_entry(text: &str, item: &str) -> Option<ItemEntry> {
    let parse = hd_syntax::parse(text.as_bytes());
    let found = items(text, &parse, true, true);
    let section = found
        .iter()
        .flat_map(|it| std::iter::once(&it.section).chain(&it.members))
        .find(|s| s.anchor == item)?;
    Some(ItemEntry {
        signature: section.signature.text.clone(),
        doc: section.doc.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::item_entry;

    #[test]
    fn an_item_and_a_documented_method_have_entries() {
        let text = "## Adds one.\npub fn bump(n: i32) -> i32:\n    n + 1\n\nstruct Point:\n    x: i32\n\nimpl Point:\n    ## The x.\n    fn get(self) -> i32: self.x\n";
        let bump = item_entry(text, "bump").unwrap();
        assert_eq!(bump.signature, "pub fn bump(n: i32) -> i32");
        assert_eq!(bump.doc.trim(), "Adds one.");
        assert!(
            item_entry(text, "Point")
                .unwrap()
                .signature
                .starts_with("struct Point")
        );
        assert_eq!(item_entry(text, "Point.get").unwrap().doc.trim(), "The x.");
        assert_eq!(item_entry(text, "missing"), None);
    }
}

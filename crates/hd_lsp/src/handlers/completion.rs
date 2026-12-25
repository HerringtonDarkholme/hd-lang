//! `textDocument/completion` and `completionItem/resolve`
//! (`cli.lsp.completion`): the names an analysis offers at a position, as
//! completion items, and an item's documentation when the editor asks
//! for it.
//!
//! An item's documentation is resolved lazily, as rust-analyzer's is: the
//! completion names each item's declaration in a small typed key
//! ([`ItemKey`]), and resolving the item renders the hover's entry for
//! that declaration (`hover::entry_markdown`), with no analysis.

use hd_driver::ide::{Candidate, Kind};
use ls_types::{CompletionItem, CompletionItemKind, CompletionItemTag, Documentation};

use crate::documentation::{Stage, entry_at};
use crate::handlers::hover;

/// Where an offered item is declared, for its documentation: the
/// completion list it came from, an output file of that list's run, the
/// declaration's anchor there, and whether the item is a field of the
/// declaration (`hd_driver::ide::Declared`). A transport carries it as
/// [`Self::words`] in the item's `data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemKey {
    pub list: u32,
    pub file: u32,
    pub anchor: [u32; 4],
    pub field: bool,
}

impl ItemKey {
    /// The key as seven numbers: list, file, the four anchor words, and
    /// 1 for a field.
    #[must_use]
    pub fn words(&self) -> [u32; 7] {
        let [a, b, c, d] = self.anchor;
        [self.list, self.file, a, b, c, d, u32::from(self.field)]
    }

    /// The key [`Self::words`] wrote; `None` for anything else.
    #[must_use]
    pub fn from_words(words: &[u32]) -> Option<Self> {
        let &[list, file, a, b, c, d, field] = words else {
            return None;
        };
        (field <= 1).then_some(ItemKey {
            list,
            file,
            anchor: [a, b, c, d],
            field: field == 1,
        })
    }
}

/// An item a completion offers, with the key that resolves its
/// documentation; `None` for a local or a module, whose hover has no doc.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub item: CompletionItem,
    pub key: Option<ItemKey>,
}

/// The items for `candidates`, in their order: each name as its label and
/// the text it inserts, a field's type as its detail, and the key of its
/// declaration in completion list `list`.
#[must_use]
pub fn items(candidates: &[Candidate], list: u32) -> Vec<Offered> {
    candidates
        .iter()
        .map(|c| Offered {
            item: CompletionItem {
                label: c.name.clone(),
                kind: Some(match c.kind {
                    Kind::Local => CompletionItemKind::VARIABLE,
                    Kind::Item => CompletionItemKind::VALUE,
                    Kind::Method => CompletionItemKind::METHOD,
                    Kind::Field => CompletionItemKind::FIELD,
                    Kind::Module => CompletionItemKind::MODULE,
                }),
                detail: c.detail.clone(),
                tags: c.deprecated.then(|| vec![CompletionItemTag::DEPRECATED]),
                ..CompletionItem::default()
            },
            key: c.declared.and_then(|d| {
                Some(ItemKey {
                    list,
                    file: u32::try_from(d.file).ok()?,
                    anchor: d.anchor,
                    field: d.field,
                })
            }),
        })
        .collect()
}

/// `item` with its documentation: what a hover on it shows, from the
/// declaration `key` names in `text`, the text of its file. Unchanged
/// when the text holds no such declaration.
///
/// Cost: two parses of `text`, one to find the declaration and one for
/// its entry.
///
/// # Errors
/// The documentation's stage failed.
pub fn resolve(
    mut item: CompletionItem,
    key: &ItemKey,
    docs: &mut Stage,
    text: &str,
) -> Result<CompletionItem, String> {
    let field = key.field.then_some(item.label.as_str());
    if let Some(at) = hd_driver::ide::declaration_offset(text, key.anchor, field)
        && let Some(entry) = entry_at(docs, text, at as usize)?
    {
        item.documentation = Some(Documentation::MarkupContent(hover::entry_markdown(&entry)));
    }
    Ok(item)
}

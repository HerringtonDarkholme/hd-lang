//! `textDocument/completion` (`cli.lsp.completion`): the names an
//! analysis offers at a position, as completion items.

use hd_driver::ide::{Candidate, Kind};
use ls_types::{CompletionItem, CompletionItemKind};

/// The items for `candidates`, in their order: each name as its label and
/// the text it inserts, a field's type as its detail.
#[must_use]
pub fn items(candidates: &[Candidate]) -> Vec<CompletionItem> {
    candidates
        .iter()
        .map(|c| CompletionItem {
            label: c.name.clone(),
            kind: Some(match c.kind {
                Kind::Local => CompletionItemKind::VARIABLE,
                Kind::Item => CompletionItemKind::VALUE,
                Kind::Method => CompletionItemKind::METHOD,
                Kind::Field => CompletionItemKind::FIELD,
                Kind::Module => CompletionItemKind::MODULE,
            }),
            detail: c.detail.clone(),
            ..CompletionItem::default()
        })
        .collect()
}

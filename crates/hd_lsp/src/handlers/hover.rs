//! `textDocument/hover` (`cli.lsp.hover`): what the name at the position
//! refers to, as Markdown. An item shows the signature and doc comment
//! `hd doc` prints for it (`hd_doc::item_entry`), the signature in an `hd`
//! code block, then the doc; a local, field or undocumented member shows
//! its name and type.

use hd_driver::ide::Kind;
use ls_types::{Hover, HoverContents, MarkupContent, MarkupKind};

use crate::analysis::Found;
use crate::text::{Encoding, Lines};

/// The hover for what an analysis found at a position of a document whose
/// text is `text`.
#[must_use]
pub fn hover(found: &Found, text: &str, encoding: Encoding) -> Hover {
    let r = &found.reference;
    let entry = r
        .item
        .as_ref()
        .zip(found.declared_in.as_ref())
        .and_then(|((_, name), file)| hd_doc::item_entry(&file.text, name));
    let value = match entry {
        Some(entry) if entry.doc.trim().is_empty() => code(&entry.signature),
        Some(entry) => format!("{}\n\n{}", code(&entry.signature), entry.doc.trim_end()),
        None => code(&match (r.kind, &r.ty, &r.item) {
            (Kind::Module, _, _) => format!("use {}", r.name),
            (Kind::Local, Some(ty), _) => format!("let {}: {ty}", r.name),
            (_, Some(ty), Some((module, name))) => format!("{module}.{name}: {ty}"),
            (_, Some(ty), None) => format!("{}: {ty}", r.name),
            (_, None, Some((module, name))) => format!("{module}.{name}"),
            (_, None, None) => r.name.clone(),
        }),
    };
    let lines = Lines::new(text);
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: Some(ls_types::Range {
            start: lines.at(r.span.0 as usize, encoding),
            end: lines.at(r.span.1 as usize, encoding),
        }),
    }
}

/// `text` in an `hd` code block.
fn code(text: &str) -> String {
    format!("```hd\n{text}\n```")
}

//! `textDocument/hover` (`cli.lsp.hover`): what the name at the position
//! refers to, as Markdown. An item shows the signature and doc comment
//! `hd doc` prints for its declaration (`hd_doc::entry_at`), the signature in an `hd`
//! code block, then the doc; a local shows its name and type.

use hd_driver::ide::Kind;
use ls_types::{Hover, HoverContents, MarkupContent, MarkupKind};

use crate::analysis::Found;
use crate::text::{Encoding, Lines};

/// The hover for what an analysis found at a position of a document whose
/// text is `text`.
#[must_use]
pub fn hover(found: &Found, text: &str, encoding: Encoding) -> Hover {
    let r = &found.reference;
    let lines = Lines::new(text);
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: markdown(found),
        }),
        range: Some(ls_types::Range {
            start: lines.at(r.span.0 as usize, encoding),
            end: lines.at(r.span.1 as usize, encoding),
        }),
    }
}

/// The same signature and documentation for editor hover and REPL `:doc`.
#[must_use]
pub fn markdown(found: &Found) -> String {
    let r = &found.reference;
    // A local's binding is a pattern, which `hd doc` does not show.
    let entry = r
        .declaration
        .zip(found.declared_in.as_ref())
        .filter(|_| !matches!(r.kind, Kind::Local | Kind::Module))
        .and_then(|((_, lo, _), file)| hd_doc::entry_at(&file.text, lo as usize));
    let value = match entry {
        Some(entry) => shown(&entry),
        None => code(&match (r.kind, &r.ty, &r.item) {
            (Kind::Module, _, _) => format!("use {}", r.name),
            (Kind::Local, Some(ty), _) => format!("let {}: {ty}", r.name),
            (Kind::Method | Kind::Field, Some(ty), _) => format!("{}: {ty}", r.name),
            (_, Some(ty), Some((module, name))) => format!("{module}.{name}: {ty}"),
            (_, Some(ty), None) => format!("{}: {ty}", r.name),
            (_, None, Some((module, name))) => format!("{module}.{name}"),
            (_, None, None) => r.name.clone(),
        }),
    };
    let mut value = value;
    if r.kind == Kind::Module
        && let Some(file) = &found.declared_in
    {
        let notices = hd_doc::module_notices(&file.text);
        if !notices.is_empty() {
            value.push_str("\n\n");
            value.push_str(notices.trim_end());
        }
    }
    value
}

/// What a hover shows for a declaration's `hd doc` entry, as Markdown:
/// a resolved completion item shows it too (`handlers::completion`).
#[must_use]
pub fn entry_markdown(entry: &hd_doc::ItemEntry) -> MarkupContent {
    MarkupContent {
        kind: MarkupKind::Markdown,
        value: shown(entry),
    }
}

/// An entry's signature in an `hd` code block, then its doc.
fn shown(entry: &hd_doc::ItemEntry) -> String {
    if entry.doc.trim().is_empty() {
        code(&entry.signature)
    } else {
        format!("{}\n\n{}", code(&entry.signature), entry.doc.trim_end())
    }
}

/// `text` in an `hd` code block.
fn code(text: &str) -> String {
    format!("```hd\n{text}\n```")
}

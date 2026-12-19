//! Stage 2: `textDocument/documentSymbol`, from the document's syntax tree
//! alone (`hd_syntax::parse`), so it answers for any text, checked or not:
//! each top-level item, with an impl's or a trait's members as children.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::DocumentSymbol;

use crate::text::Encoding;

/// The symbols of a document's text, in source order. Cost: one parse and
/// one walk over the top level and one level of members.
#[must_use]
pub fn document_symbols(text: &str, encoding: Encoding) -> Vec<DocumentSymbol> {
    todo!()
}

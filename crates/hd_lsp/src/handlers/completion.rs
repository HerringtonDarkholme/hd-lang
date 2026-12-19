//! Stage 3: `textDocument/completion`. After a `.`, the members of the
//! receiver's type (`Output::members_at`); after `use`, module paths;
//! elsewhere the names in scope (`Output::names_at`) and the keywords.
//! The REPL completes through the same function.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::{CompletionItem, Position};

use crate::analysis::Snapshot;

/// The completions at `position` of `file`, sorted by label.
#[must_use]
pub fn completion(snapshot: &Snapshot, file: &str, position: Position) -> Vec<CompletionItem> {
    todo!()
}

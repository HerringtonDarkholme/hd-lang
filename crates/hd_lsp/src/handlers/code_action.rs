//! Stage 4: `textDocument/codeAction` from the checker's fix-its: one quick
//! fix per fix-it of a finding whose range meets the request's, its edits
//! as a workspace edit; an exact fix-it is the preferred action, as
//! `hd check --fix` applies it (`cli.check.fix.safe`).
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::{CodeActionOrCommand, Range, Uri};

use crate::analysis::Snapshot;

/// The quick fixes for `range` of `file`; `uri_of` names an edited file's
/// URI by its project path and absolute path.
#[must_use]
pub fn code_actions(
    snapshot: &Snapshot,
    file: &str,
    range: Range,
    uri_of: &dyn Fn(&str, &str) -> Option<Uri>,
) -> Vec<CodeActionOrCommand> {
    todo!()
}

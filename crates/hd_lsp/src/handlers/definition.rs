//! Stage 2: `textDocument/definition`. The name at the position resolves
//! through the driver (`Output::reference_at`) to its declaration's span.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use ls_types::{GotoDefinitionResponse, Position, Uri};

use crate::analysis::Snapshot;

/// Where the name at `position` of `file` is declared; `uri_of` names a
/// file's URI by its project path and absolute path. `None` for a name
/// with no declaration in a file the project can open (a built-in).
#[must_use]
pub fn definition(
    snapshot: &Snapshot,
    file: &str,
    position: Position,
    uri_of: &dyn Fn(&str, &str) -> Option<Uri>,
) -> Option<GotoDefinitionResponse> {
    todo!()
}

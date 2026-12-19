//! Stage 1: `textDocument/publishDiagnostics` from a check's findings
//! (`cli.lsp.diagnostics.mapping`): severity 1 or 2, the diagnostic code,
//! source `hd`, the secondary labels as related information.
#![allow(
    unused_variables,
    clippy::needless_pass_by_value,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use ls_types::{Diagnostic, PublishDiagnosticsParams, Uri};

use crate::analysis::{FileFindings, Finding};

/// One LSP diagnostic of a finding; `uri_of` names a related file's URI by
/// its project path and absolute path, keeping an open document's URI.
#[must_use]
pub fn diagnostic(finding: &Finding, uri_of: &dyn Fn(&str, &str) -> Option<Uri>) -> Diagnostic {
    todo!()
}

/// The notification for one file: its URI, the version of the open
/// document the findings are for, and its diagnostics.
#[must_use]
pub fn publish(
    file: &FileFindings,
    uri: Uri,
    version: Option<i32>,
    uri_of: &dyn Fn(&str, &str) -> Option<Uri>,
) -> PublishDiagnosticsParams {
    todo!()
}

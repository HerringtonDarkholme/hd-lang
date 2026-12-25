#![forbid(unsafe_code)]

use hd_base::Span;

pub mod buf;
pub use buf::{CauseKind, DiagBuf, DiagMark, FixEdit, FixSafety, INTERNAL_ERROR, RootKey};

mod codes;
pub mod suggest;
pub use codes::Code;
pub use hd_base::json::quote;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// An owned fix before diagnostics enter the pooled `DiagBuf` columns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticFix {
    pub message: String,
    pub safety: FixSafety,
    pub edits: Vec<(Span, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    pub primary: Span,
    /// What the user reads: the situation, not the code.
    pub message: String,
    pub fixes: Vec<DiagnosticFix>,
}

impl Diagnostic {
    #[must_use]
    pub fn error(code: Code, primary: Span, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            primary,
            message: message.into(),
            fixes: Vec::new(),
        }
    }

    /// A compiler bug, as the row [`DiagBuf::internal_error`] makes of it.
    #[must_use]
    pub fn internal_error(primary: Span, message: &str) -> Self {
        let mut row = DiagBuf::default();
        row.internal_error(primary, message);
        Self::error(row.code[0], primary, format!("{INTERNAL_ERROR}{message}"))
    }
}

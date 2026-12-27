use crate::Span;

pub mod buf;
pub use buf::{DiagBuf, FixEdit, FixSafety};

mod codes;
pub use crate::json::quote;
pub use codes::Code;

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
}

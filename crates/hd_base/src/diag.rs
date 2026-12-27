use std::borrow::Cow;

use crate::Span;

pub mod buf;
pub use buf::{DiagBuf, FixEdit, FixSafety};

pub use crate::json::quote;

/// A diagnostic's code: its name. The stages in hd have the list of all, in
/// the order that ranks them (`selfhost/src/syntax/codes.hd`), and send names;
/// the constants are those that this side reports itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code(Cow<'static, str>);

impl Code {
    pub const INSTANTIATION_TOO_DEEP: Code = Code::of("instantiation-too-deep");
    pub const INVALID_MANIFEST: Code = Code::of("invalid-manifest");
    pub const MISSING_ENTRY_POINT: Code = Code::of("missing-entry-point");
    pub const MODULE_CYCLE: Code = Code::of("module-cycle");
    pub const PACKAGE_CYCLE: Code = Code::of("package-cycle");
    pub const SIMD_BITCAST_SIZE: Code = Code::of("simd-bitcast-size");
    pub const SIMD_LANE_COUNT: Code = Code::of("simd-lane-count");
    pub const TYPE_TOO_LARGE: Code = Code::of("type-too-large");
    /// A stage that stopped with a compiler bug, whose report has no code.
    pub const UNSUPPORTED: Code = Code::of("unsupported");

    const fn of(name: &'static str) -> Self {
        Code(Cow::Borrowed(name))
    }

    /// The code that a stage names.
    #[must_use]
    pub fn named(name: &str) -> Self {
        Code(Cow::Owned(name.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl PartialEq<&str> for Code {
    fn eq(&self, name: &&str) -> bool {
        self.0 == *name
    }
}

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

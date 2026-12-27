//! Diagnostic records as columns (`docs/compiler/data-structures.md` §3.8) in the
//! order that jobs report them. `selfhost/src/diag/settled.hd` orders them and
//! makes their reports.

use crate::{Range32, Span};

use crate::diag::{Code, Severity};

/// What an internal error's message starts with
/// ([`DiagBuf::internal_error`]). It names no diagnostic code: the
/// specification's table has none for a compiler bug.
const INTERNAL_ERROR: &str = "internal-error: ";

/// Exact is mechanically safe to apply, so a CLI `--fix` mode may try it;
/// checker fixing also keeps it only if the check adds no diagnostic
/// (`selfhost/src/diag/fix.hd`). Lint fixing has an additional
/// behavior-preservation bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixSafety {
    Exact,
    Suggestion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixEdit {
    pub span: Span,
    pub text: Range32,
}

/// One row per diagnostic, plus pooled parts. Messages are kept as text
/// here; the design's `MsgId` templates come with the generated code list.
#[derive(Clone, Debug, Default)]
pub struct DiagBuf {
    pub code: Vec<Code>,
    pub severity: Vec<Severity>,
    pub primary: Vec<Span>,
    pub message: Vec<Range32>,
    pub fixes: Vec<Range32>,
    pub fix_title: Vec<Range32>,
    pub fix_safety: Vec<FixSafety>,
    pub fix_edits: Vec<Range32>,
    pub edits: Vec<FixEdit>,
    pub text: String,
    /// Secondary source locations, sparse because most diagnostics have none.
    /// Like rustc's `MultiSpan`, labels are distinct from the primary location.
    /// One hash probe per lookup; storage grows only with labelled diagnostics.
    labels: crate::HashMap<usize, Vec<(Span, String)>>,
}

impl DiagBuf {
    fn text(&mut self, s: &str) -> Range32 {
        let start = u32::try_from(self.text.len()).expect("diag text");
        self.text.push_str(s);
        Range32::new(start, u32::try_from(s.len()).expect("diag text"))
    }

    #[must_use]
    pub fn get_text(&self, r: Range32) -> &str {
        &self.text[r.range()]
    }

    /// Pushes one diagnostic.
    pub fn push(&mut self, code: Code, severity: Severity, primary: Span, message: &str) {
        let message = self.text(message);
        self.code.push(code);
        self.severity.push(severity);
        self.primary.push(primary);
        self.message.push(message);
        let nf = u32::try_from(self.fix_title.len()).expect("fixes");
        self.fixes.push(Range32::new(nf, 0));
    }

    /// Attaches a fix-it to the diagnostic pushed last: its title and the
    /// edits that apply it, each a span and the text that replaces it.
    pub fn add_fix(&mut self, title: &str, safety: FixSafety, edits: &[(Span, &str)]) {
        let Some(row) = self.fixes.last_mut() else {
            return;
        };
        row.len += 1;
        let title = self.text(title);
        let start = u32::try_from(self.edits.len()).expect("edits");
        self.fix_title.push(title);
        self.fix_safety.push(safety);
        self.fix_edits.push(Range32::new(
            start,
            u32::try_from(edits.len()).expect("edits"),
        ));
        for (span, text) in edits {
            let text = self.text(text);
            self.edits.push(FixEdit { span: *span, text });
        }
    }

    /// Labels the last diagnostic's secondary source location.
    pub fn add_label(&mut self, span: Span, message: &str) {
        if let Some(row) = self.len().checked_sub(1) {
            self.labels
                .entry(row)
                .or_default()
                .push((span, message.to_owned()));
        }
    }

    #[must_use]
    pub fn labels(&self, row: usize) -> &[(Span, String)] {
        self.labels.get(&row).map_or(&[], Vec::as_slice)
    }

    /// Error-severity diagnostic.
    pub fn error(&mut self, code: Code, primary: Span, message: &str) {
        self.push(code, Severity::Error, primary, message);
    }

    /// Reports a failed check of the compiler's own work, a compiler bug:
    /// an error with no diagnostic code, its message led by
    /// [`INTERNAL_ERROR`]. The row keeps the internal `unsupported` code,
    /// which marks a stage that stopped, so every count of stopped
    /// stages still sees it; its report has no code.
    pub fn internal_error(&mut self, primary: Span, message: &str) {
        let text = format!("{INTERNAL_ERROR}{message}");
        self.push(Code::UNSUPPORTED, Severity::Error, primary, &text);
    }

    /// Appends another buffer's diagnostics, fix-its included.
    pub fn append(&mut self, other: &DiagBuf) {
        for i in 0..other.len() {
            self.append_row(other, i);
        }
    }

    /// Appends row `i` of `other` and its fix-its.
    pub fn append_row(&mut self, other: &DiagBuf, i: usize) {
        self.push(
            other.code[i].clone(),
            other.severity[i],
            other.primary[i],
            other.get_text(other.message[i]),
        );
        for (span, message) in other.labels(i) {
            self.add_label(*span, message);
        }
        let fixes = other.fixes[i];
        for f in fixes.start..fixes.start + fixes.len {
            let f = f as usize;
            let edits: Vec<(Span, &str)> = other.edits[other.fix_edits[f].range()]
                .iter()
                .map(|e| (e.span, other.get_text(e.text)))
                .collect();
            self.add_fix(
                other.get_text(other.fix_title[f]),
                other.fix_safety[f],
                &edits,
            );
        }
    }

    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.severity.contains(&Severity::Error)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.code.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }
}

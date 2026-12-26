//! Diagnostic records as columns (`docs/compiler/data-structures.md` §3.8) and the compact
//! and JSON renderers (`crates/hd_tir/DESIGN.md` §4.14).

use hd_base::SliceSort as _;
use std::fmt::Write as _;

use hd_base::{Range32, Span};

use crate::{Code, Severity};

/// What an internal error's message starts with
/// ([`DiagBuf::internal_error`]). It names no diagnostic code: the
/// specification's table has none for a compiler bug.
pub const INTERNAL_ERROR: &str = "internal-error: ";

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
    labels: hd_base::HashMap<usize, Vec<(Span, String)>>,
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
    /// stages still sees it; it renders with no code ([`Self::shown_code`]).
    pub fn internal_error(&mut self, primary: Span, message: &str) {
        let text = format!("{INTERNAL_ERROR}{message}");
        self.push(Code::Unsupported, Severity::Error, primary, &text);
    }

    /// Whether row `i` is an internal error ([`Self::internal_error`]).
    #[must_use]
    pub fn is_internal(&self, i: usize) -> bool {
        self.code[i] == Code::Unsupported
            && self.get_text(self.message[i]).starts_with(INTERNAL_ERROR)
    }

    /// The code row `i` shows: its own, or none for an internal error.
    #[must_use]
    pub fn shown_code(&self, i: usize) -> Option<Code> {
        (!self.is_internal(i)).then_some(self.code[i])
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
            other.code[i],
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

    /// Drops each diagnostic that repeats an earlier one exactly: its
    /// code, severity, span, message and fix-its (`crates/hd_tir/DESIGN.md`
    /// §4.14 "Order"). Two tasks that each report one fact of an item,
    /// such as its header check and its body running out of fuel at its
    /// header, report it once. One hash probe per row; only rows that
    /// share a code, span and message are compared further.
    pub fn dedup_exact(&mut self) {
        use std::hash::{BuildHasher as _, Hash as _, Hasher as _};
        type Key<'a> = (u16, u32, u32, u32, &'a str, u64);
        let mut kept: hd_base::HashMap<Key<'_>, Vec<usize>> = hd_base::HashMap::default();
        let mut dup = vec![false; self.len()];
        let mut any = false;
        for (i, d) in dup.iter_mut().enumerate() {
            let p = self.primary[i];
            // Hash secondary content once, rather than comparing a new label
            // against every earlier row with the same primary/message.
            let labels = if self.labels(i).is_empty() {
                0
            } else {
                let mut h = hd_base::hash::FixedState::default().build_hasher();
                for (span, message) in self.labels(i) {
                    span.file.raw().hash(&mut h);
                    span.lo.hash(&mut h);
                    span.hi.hash(&mut h);
                    message.hash(&mut h);
                }
                h.finish()
            };
            let key = (
                self.code[i] as u16,
                p.file.raw(),
                p.lo,
                p.hi,
                self.get_text(self.message[i]),
                labels,
            );
            let rows = kept.entry(key).or_default();
            if rows.iter().any(|&j| self.same_parts(i, j)) {
                *d = true;
                any = true;
            } else {
                rows.push(i);
            }
        }
        drop(kept);
        if !any {
            return;
        }
        let mut out = DiagBuf::default();
        for (i, _) in dup.iter().enumerate().filter(|(_, d)| !**d) {
            out.append_row(self, i);
        }
        *self = out;
    }

    /// Whether rows `i` and `j`, of one code, span and message, have the
    /// same severity, secondary labels and fix-its.
    fn same_parts(&self, i: usize, j: usize) -> bool {
        let fixes = |r: usize| {
            let f = self.fixes[r];
            (f.start..f.start + f.len).map(|k| {
                let k = k as usize;
                (
                    self.get_text(self.fix_title[k]),
                    self.fix_safety[k],
                    self.edits[self.fix_edits[k].range()]
                        .iter()
                        .map(|e| (e.span, self.get_text(e.text)))
                        .collect::<Vec<_>>(),
                )
            })
        };
        self.severity[i] == self.severity[j]
            && self.labels(i) == self.labels(j)
            && fixes(i).eq(fixes(j))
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

    /// Content order (`crates/hd_sched/DESIGN.md` §6.5): by file, position, then code.
    #[must_use]
    pub fn content_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.len()).collect();
        order.sort_stable_by_key(|&i| {
            (
                self.primary[i].file.raw(),
                self.primary[i].lo,
                self.code[i].as_str(),
            )
        });
        order
    }

    /// These diagnostics, each a row in [`Self::content_order`]. cost: one
    /// copy of each.
    #[must_use]
    pub fn in_content_order(&self) -> DiagBuf {
        let mut out = DiagBuf::default();
        for i in self.content_order() {
            out.append_row(self, i);
        }
        out
    }

    /// Compact form: `severity: location: code: message`, in content order.
    /// `location` is the caller's `file:line:column` (or byte range). The
    /// message's leading code, if it repeats the code, is dropped so the
    /// code prints once.
    #[must_use]
    pub fn render_compact(&self, location: &dyn Fn(Span) -> String) -> String {
        let mut out = String::new();
        for i in self.content_order() {
            self.render_row(i, location, &mut out);
        }
        out
    }

    /// Row `i` in the compact form of [`Self::render_compact`], one line.
    pub fn render_row(&self, i: usize, location: &dyn Fn(Span) -> String, out: &mut String) {
        let p = self.primary[i];
        let sev = match self.severity[i] {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let text = self.get_text(self.message[i]);
        if let Some(code) = self.shown_code(i).map(Code::as_str) {
            let message = text
                .strip_prefix(code)
                .and_then(|rest| rest.strip_prefix(": "))
                .unwrap_or(text);
            let _ = writeln!(out, "{sev}: {}: {code}: {message}", location(p));
        } else {
            let _ = writeln!(out, "{sev}: {}: {text}", location(p));
        }
        for (span, message) in self.labels(i) {
            let _ = writeln!(out, "  note: {}: {message}", location(*span));
        }
    }

    /// JSON form: one object per diagnostic, in content order.
    #[must_use]
    pub fn render_json(&self) -> String {
        let mut out = String::from("[");
        for (n, i) in self.content_order().into_iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            let p = self.primary[i];
            let _ = write!(
                out,
                "{{\"code\":{},\"file\":{},\"lo\":{},\"hi\":{},\"message\":{}",
                self.shown_code(i)
                    .map_or_else(|| "null".to_owned(), |c| format!("\"{}\"", c.as_str())),
                p.file.raw(),
                p.lo,
                p.hi,
                crate::quote(self.get_text(self.message[i]))
            );
            if !self.labels(i).is_empty() {
                out.push_str(",\"labels\":[");
                for (n, (span, message)) in self.labels(i).iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    let _ = write!(
                        out,
                        "{{\"file\":{},\"lo\":{},\"hi\":{},\"message\":{}}}",
                        span.file.raw(),
                        span.lo,
                        span.hi,
                        crate::quote(message)
                    );
                }
                out.push(']');
            }
            out.push('}');
        }
        out.push(']');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::DiagBuf;
    use crate::Code;
    use hd_base::{FileId, Span};

    #[test]
    fn secondary_labels_follow_rows_through_append_and_dedup() {
        let span = Span {
            file: FileId::from_raw(2),
            lo: 5,
            hi: 9,
        };
        let mut a = DiagBuf::default();
        a.error(Code::OverlappingImpl, span, "overlap");
        a.add_label(span, "other implementation");
        let mut b = DiagBuf::default();
        b.append(&a);
        b.append(&a);
        b.dedup_exact();
        assert_eq!(b.len(), 1);
        assert_eq!(b.labels(0), a.labels(0));
        b.error(Code::OverlappingImpl, span, "overlap");
        b.add_label(span, "different implementation");
        b.dedup_exact();
        assert_eq!(
            b.len(),
            2,
            "different secondary spans/labels are not duplicates"
        );
        assert_eq!(b.labels(0), a.labels(0));
        assert!(
            b.render_compact(&|_| "x.hd:2:1".into())
                .contains("note: x.hd:2:1: other implementation")
        );
        assert!(
            b.render_json()
                .contains("\"labels\":[{\"file\":2,\"lo\":5,\"hi\":9")
        );
    }

    #[test]
    fn diagnostics_render_in_content_order() {
        let mut b = DiagBuf::default();
        let s = |lo| Span {
            file: FileId::from_raw(0),
            lo,
            hi: lo + 1,
        };
        b.error(Code::SyntaxError, s(9), "late");
        b.error(Code::SyntaxError, s(2), "early");
        let text = b.render_compact(&|_| "a.hd:1:1".into());
        assert!(text.find("early").expect("early") < text.find("late").expect("late"));
        assert!(b.render_json().starts_with("[{\"code\":\"syntax-error\""));
    }

    #[test]
    fn an_internal_error_renders_with_no_code() {
        let mut b = DiagBuf::default();
        let at = Span {
            file: FileId::from_raw(0),
            lo: 0,
            hi: 0,
        };
        b.internal_error(
            at,
            "the compiler hit a bug in stage Body (x); please report it",
        );
        b.error(Code::Unsupported, at, "stage Body: y is not supported");
        assert!(b.is_internal(0) && !b.is_internal(1));
        assert_eq!(b.shown_code(0), None);
        let text = b.render_compact(&|_| "a.hd:1:1".into());
        assert!(
            text.contains("error: a.hd:1:1: internal-error: the compiler hit a bug"),
            "{text}"
        );
        assert!(
            text.contains("a.hd:1:1: unsupported: stage Body: y"),
            "{text}"
        );
        assert!(b.render_json().contains("{\"code\":null,"));
    }
}

//! Diagnostic records as columns (`docs/compiler/data-structures.md` §3.8) and the compact
//! and JSON renderers (`crates/hd_tir/DESIGN.md` §4.14).

use hd_base::SliceSort as _;
use std::fmt::Write as _;

use hd_base::{DefId, Range32, Span};

use crate::{Code, Severity};

/// What an internal error's message starts with
/// ([`DiagBuf::internal_error`]). It names no diagnostic code: the
/// specification's table has none for a compiler bug.
pub const INTERNAL_ERROR: &str = "internal-error: ";

/// Exact is mechanically safe to apply, so a CLI `--fix` mode may try it;
/// checker fixing also keeps it only if the check adds no diagnostic
/// (`crates/hd_command/src/fix.rs`). Lint fixing has an additional
/// behavior-preservation bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixSafety {
    Exact,
    Suggestion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CauseKind {
    Type,
    Name,
    Bound,
    Row,
    Init,
    Syntax,
}

/// One diagnostic per root cause (§4.14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootKey {
    pub item: DefId,
    pub cause: CauseKind,
    pub value: u32,
}

/// A `DiagBuf` rollback point: its columns' lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagMark {
    rows: u32,
    fix_title: u32,
    edits: u32,
    text: u32,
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
    pub root: Vec<Option<RootKey>>,
    pub fix_title: Vec<Range32>,
    pub fix_safety: Vec<FixSafety>,
    pub fix_edits: Vec<Range32>,
    pub edits: Vec<FixEdit>,
    pub text: String,
    /// Secondary source locations, sparse because most diagnostics have none.
    /// Like rustc's `MultiSpan`, labels are distinct from the primary location.
    /// One hash probe per lookup; storage grows only with labelled diagnostics.
    labels: hd_base::HashMap<usize, Vec<(Span, String)>>,
    /// The row that reports each root (§4.14), for the rows below
    /// `rooted`: one hash probe per push instead of a scan of the `root`
    /// column. A row a decoder pushes onto the columns directly is
    /// indexed by the next [`Self::push`], so every row is indexed once.
    root_row: hd_base::HashMap<RootKey, u32>,
    rooted: u32,
    /// Index steps taken: probes, rows indexed and rows unindexed.
    #[cfg(test)]
    root_work: usize,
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

    /// Pushes one diagnostic; a second one with the same root is dropped.
    pub fn push(
        &mut self,
        code: Code,
        severity: Severity,
        primary: Span,
        message: &str,
        root: Option<RootKey>,
    ) -> bool {
        if let Some(key) = root {
            self.index_roots();
            #[cfg(test)]
            {
                self.root_work += 1;
            }
            let row = u32::try_from(self.root.len()).expect("diags");
            match self.root_row.entry(key) {
                hd_base::hash::hash_map::Entry::Occupied(_) => return false,
                hd_base::hash::hash_map::Entry::Vacant(v) => {
                    v.insert(row);
                }
            }
            self.rooted = row + 1;
        }
        let message = self.text(message);
        self.code.push(code);
        self.severity.push(severity);
        self.primary.push(primary);
        self.message.push(message);
        let nf = u32::try_from(self.fix_title.len()).expect("fixes");
        self.fixes.push(Range32::new(nf, 0));
        self.root.push(root);
        true
    }

    /// Indexes the rows pushed onto the `root` column since the last
    /// [`Self::push`] without it, keeping the first row of each root.
    fn index_roots(&mut self) {
        let n = u32::try_from(self.root.len()).expect("diags");
        for row in self.rooted..n {
            #[cfg(test)]
            {
                self.root_work += 1;
            }
            if let Some(key) = self.root[row as usize] {
                self.root_row.entry(key).or_insert(row);
            }
        }
        self.rooted = n;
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

    /// Marks the fix-it attached last as exact: the caller has proved it
    /// is the one correction.
    pub fn exact_last_fix(&mut self) {
        let has = self.fixes.last().is_some_and(|row| row.len > 0);
        if let (true, Some(safety)) = (has, self.fix_safety.last_mut()) {
            *safety = FixSafety::Exact;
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

    /// Error-severity diagnostic with no root key.
    pub fn error(&mut self, code: Code, primary: Span, message: &str) {
        self.push(code, Severity::Error, primary, message, None);
    }

    /// Reports a failed check of the compiler's own work, a compiler bug:
    /// an error with no diagnostic code, its message led by
    /// [`INTERNAL_ERROR`]. The row keeps the internal `unsupported` code,
    /// which marks a stage that stopped, so every count of stopped
    /// stages still sees it; it renders with no code ([`Self::shown_code`]).
    pub fn internal_error(&mut self, primary: Span, message: &str) {
        let text = format!("{INTERNAL_ERROR}{message}");
        self.push(Code::Unsupported, Severity::Error, primary, &text, None);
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
        self.append_if(other, &|_| true);
    }

    /// [`Self::append`] of only the diagnostics whose code `keep` takes,
    /// in their order.
    pub fn append_if(&mut self, other: &DiagBuf, keep: &dyn Fn(Code) -> bool) {
        for i in 0..other.len() {
            if keep(other.code[i]) {
                self.append_row(other, i);
            }
        }
    }

    /// [`Self::append`] of only the diagnostics whose place `keep` takes,
    /// in their order.
    pub fn append_at(&mut self, other: &DiagBuf, keep: &dyn Fn(Span) -> bool) {
        for i in 0..other.len() {
            if keep(other.primary[i]) {
                self.append_row(other, i);
            }
        }
    }

    /// Appends row `i` of `other` and its fix-its, unless its root
    /// is reported already.
    pub fn append_row(&mut self, other: &DiagBuf, i: usize) {
        if !self.push(
            other.code[i],
            other.severity[i],
            other.primary[i],
            other.get_text(other.message[i]),
            other.root[i],
        ) {
            return;
        }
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
            && self.root[i] == self.root[j]
            && self.labels(i) == self.labels(j)
            && fixes(i).eq(fixes(j))
    }

    /// A rollback point: every column's length (`crates/hd_check/DESIGN.md` (type checking) §3.5).
    #[must_use]
    pub fn mark(&self) -> DiagMark {
        let n = |v: usize| u32::try_from(v).expect("diags");
        DiagMark {
            rows: n(self.code.len()),
            fix_title: n(self.fix_title.len()),
            edits: n(self.edits.len()),
            text: n(self.text.len()),
        }
    }

    /// Drops every diagnostic pushed since `m`.
    pub fn truncate(&mut self, m: DiagMark) {
        let rows = m.rows as usize;
        for row in m.rows..self.rooted {
            #[cfg(test)]
            {
                self.root_work += 1;
            }
            if let Some(key) = self.root[row as usize]
                && self.root_row.get(&key) == Some(&row)
            {
                self.root_row.remove(&key);
            }
        }
        self.rooted = self.rooted.min(m.rows);
        for row in rows..self.len() {
            self.labels.remove(&row);
        }
        self.code.truncate(rows);
        self.severity.truncate(rows);
        self.primary.truncate(rows);
        self.message.truncate(rows);
        self.fixes.truncate(rows);
        self.root.truncate(rows);
        self.fix_title.truncate(m.fix_title as usize);
        self.fix_safety.truncate(m.fix_title as usize);
        self.fix_edits.truncate(m.fix_title as usize);
        self.edits.truncate(m.edits as usize);
        self.text.truncate(m.text as usize);
    }

    /// The error-severity diagnostics pushed since `m`.
    #[must_use]
    pub fn errors_since(&self, m: DiagMark) -> usize {
        self.error_codes_since(m).count()
    }

    /// The codes of the error-severity diagnostics pushed since `m`, in
    /// push order.
    pub fn error_codes_since(&self, m: DiagMark) -> impl Iterator<Item = Code> + '_ {
        let from = (m.rows as usize).min(self.code.len());
        self.code[from..]
            .iter()
            .zip(&self.severity[from..])
            .filter(|(_, s)| **s == Severity::Error)
            .map(|(c, _)| *c)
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
    use super::{CauseKind, DiagBuf, DiagMark, RootKey};
    use crate::{Code, Severity};
    use hd_base::{DefId, FileId, Span};

    #[test]
    fn secondary_labels_follow_rows_through_append_dedup_and_rollback() {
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
        let mark = b.mark();
        b.error(Code::OverlappingImpl, span, "overlap");
        b.add_label(span, "different implementation");
        b.dedup_exact();
        assert_eq!(
            b.len(),
            2,
            "different secondary spans/labels are not duplicates"
        );
        b.truncate(mark);
        assert_eq!(b.labels(0), a.labels(0));
        assert_eq!(b.labels(1), []);
        assert!(
            b.render_compact(&|_| "x.hd:2:1".into())
                .contains("note: x.hd:2:1: other implementation")
        );
        assert!(
            b.render_json()
                .contains("\"labels\":[{\"file\":2,\"lo\":5,\"hi\":9")
        );
        let mut filtered = DiagBuf::default();
        filtered.append_if(&b, &|_| false);
        assert!(filtered.is_empty());
        assert_eq!(filtered.labels(0), []);
    }

    #[test]
    fn one_diagnostic_per_root_and_content_order() {
        let mut b = DiagBuf::default();
        let root = Some(RootKey {
            item: DefId::from_raw(1),
            cause: CauseKind::Type,
            value: 0,
        });
        let s = |lo| Span {
            file: FileId::from_raw(0),
            lo,
            hi: lo + 1,
        };
        assert!(b.push(Code::SyntaxError, Severity::Error, s(9), "late", None));
        assert!(b.push(Code::SyntaxError, Severity::Error, s(2), "early", root));
        assert!(!b.push(Code::SyntaxError, Severity::Error, s(3), "dup", root));
        let text = b.render_compact(&|_| "a.hd:1:1".into());
        assert!(text.find("early").expect("early") < text.find("late").expect("late"));
        assert!(b.render_json().starts_with("[{\"code\":\"syntax-error\""));
    }

    /// A buffer of `n` rooted rows: pushed, appended, decoded onto bare
    /// columns and rolled back. Returns the index steps taken.
    fn rooted_rows(n: u32) -> usize {
        let key = |v: u32| {
            Some(RootKey {
                item: DefId::from_raw(v % 7),
                cause: CauseKind::Name,
                value: v,
            })
        };
        let at = Span {
            file: FileId::from_raw(0),
            lo: 0,
            hi: 0,
        };
        let mut b = DiagBuf::default();
        for v in 0..n {
            assert!(b.push(Code::SyntaxError, Severity::Error, at, "x", key(v)));
            assert!(!b.push(Code::SyntaxError, Severity::Error, at, "y", key(v)));
        }
        let mut all = DiagBuf::default();
        all.append(&b);
        all.append(&b);
        assert_eq!(all.len(), n as usize);
        // A decoder's rows, pushed onto the columns directly
        // (`hd_driver::package_result`), are indexed by the next push.
        let mut decoded = DiagBuf::default();
        decoded.text.clone_from(&b.text);
        decoded.code.clone_from(&b.code);
        decoded.severity.clone_from(&b.severity);
        decoded.primary.clone_from(&b.primary);
        decoded.message.clone_from(&b.message);
        decoded.fixes.clone_from(&b.fixes);
        decoded.root.clone_from(&b.root);
        let half = decoded.mark();
        decoded.append(&b);
        assert_eq!(decoded.len(), n as usize);
        assert!(decoded.push(Code::SyntaxError, Severity::Error, at, "z", key(n)));
        // A rollback forgets the roots of the rows it drops, and only those.
        let mark = DiagMark {
            rows: n / 2,
            ..half
        };
        decoded.truncate(mark);
        assert!(!decoded.push(Code::SyntaxError, Severity::Error, at, "z", key(0)));
        assert!(decoded.push(Code::SyntaxError, Severity::Error, at, "z", key(n - 1)));
        assert!(decoded.push(Code::SyntaxError, Severity::Error, at, "z", key(n)));
        b.root_work + all.root_work + decoded.root_work
    }

    #[test]
    fn pathological_rooted_rows_take_linear_index_work() {
        let small = rooted_rows(2_000);
        let large = rooted_rows(20_000);
        assert!(small <= 8 * 2_000, "2,000 rows: {small} steps");
        assert!(large <= 8 * 20_000, "20,000 rows: {large} steps");
        assert!(large <= 11 * small, "{small} then {large} steps");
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

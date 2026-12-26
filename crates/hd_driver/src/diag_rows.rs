//! The diagnostic-row layout a `check` entry (entry layout 6) and an
//! analysis cache entry share: each row's code, severity, primary span,
//! message and fix-its, then what the caller's form has of it besides.
//! hd writes a `check` entry's (`Rows` of `selfhost/src/check/kept.hd`). Spans
//! are line-relative ([`Lines`]). Cost: one pass over the rows.

use hd_base::wire::{Reader, Writer};
use hd_base::{FileId, Span};
use hd_diag::{Code, DiagBuf, FixSafety, Severity};

use crate::Lines;

/// Writes every row of `diags`; `labels` writes row `i`'s labels.
#[cfg(feature = "analysis")]
pub(crate) fn write_rows(
    w: &mut Writer,
    diags: &DiagBuf,
    lines: &Lines<'_>,
    mut labels: impl FnMut(&mut Writer, usize),
) {
    w.len_of(&diags.code);
    for i in 0..diags.len() {
        w.str(diags.code[i].as_str());
        w.u8(u8::from(diags.severity[i] == Severity::Warning));
        lines.write(w, diags.primary[i].lo);
        lines.write(w, diags.primary[i].hi);
        w.str(diags.get_text(diags.message[i]));
        let fixes = diags.fixes[i];
        w.u32(fixes.len);
        for f in fixes.start..fixes.start + fixes.len {
            let f = f as usize;
            w.str(diags.get_text(diags.fix_title[f]));
            w.u8(u8::from(diags.fix_safety[f] == FixSafety::Suggestion));
            let edits = diags.fix_edits[f];
            w.u32(edits.len);
            for e in &diags.edits[edits.range()] {
                lines.write(w, e.span.lo);
                lines.write(w, e.span.hi);
                w.str(diags.get_text(e.text));
            }
        }
        labels(w, i);
    }
}

/// One span in `file`, as [`write_rows`] writes it.
pub(crate) fn read_span(r: &mut Reader<'_>, lines: &Lines<'_>, file: FileId) -> Span {
    let lo = lines.read(r);
    Span {
        file,
        lo,
        hi: lines.read(r),
    }
}

/// Reads [`write_rows`] into `file`. `code` names each row's code and
/// `labels` reads what follows it; `None` on an unknown code or a bad tag.
pub(crate) fn read_rows(
    r: &mut Reader<'_>,
    lines: &Lines<'_>,
    file: FileId,
    code: impl Fn(&str) -> Option<Code>,
    mut labels: impl FnMut(&mut Reader<'_>, &mut DiagBuf) -> Option<()>,
) -> Option<DiagBuf> {
    let mut buf = DiagBuf::default();
    for _ in 0..r.count() {
        let code = code(r.str())?;
        let severity = match r.u8() {
            0 => Severity::Error,
            1 => Severity::Warning,
            _ => return None,
        };
        let primary = read_span(r, lines, file);
        buf.push(code, severity, primary, r.str());
        for _ in 0..r.count() {
            let title = r.str();
            let safety = match r.u8() {
                0 => FixSafety::Exact,
                1 => FixSafety::Suggestion,
                _ => return None,
            };
            let edits: Vec<(Span, &str)> = (0..r.count())
                .map(|_| (read_span(r, lines, file), r.str()))
                .collect();
            buf.add_fix(title, safety, &edits);
        }
        labels(r, &mut buf)?;
    }
    Some(buf)
}

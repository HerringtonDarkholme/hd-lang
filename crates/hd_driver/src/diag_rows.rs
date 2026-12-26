//! The diagnostic-row layout a `check` entry (entry layout 6) and an
//! analysis cache entry share: each row's code, severity, primary span,
//! message and fix-its, then what the caller's form has of it besides.
//! hd writes a `check` entry's (`Rows` of `selfhost/src/check/kept.hd`). Spans
//! are line-relative ([`Lines`]). Cost: one pass over the rows.

use hd_base::wire::Reader;
use hd_base::{FileId, Span};
use hd_diag::{Code, DiagBuf, FixSafety, Severity};

use crate::Lines;

/// One span in `file`, as an offset into a code line at each end.
pub(crate) fn read_span(r: &mut Reader<'_>, lines: &Lines<'_>, file: FileId) -> Span {
    let lo = lines.read(r);
    Span {
        file,
        lo,
        hi: lines.read(r),
    }
}

/// Reads the rows of an entry into `file`. `code` names each row's code and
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

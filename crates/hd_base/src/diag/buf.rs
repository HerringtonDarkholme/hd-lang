//! The diagnostics of a run in the order that jobs report them, each as the
//! bytes that `selfhost/src/diag/rows.hd` writes and reads. Rust reports a few
//! itself and passes the others on; `selfhost/src/diag/settled.hd` orders them
//! and makes their reports.

use crate::diag::{Code, Severity};
use crate::wire::{Reader, Writer};
use crate::{FileId, Span};

/// What an internal error's message starts with
/// ([`DiagBuf::internal_error`]). It names no diagnostic code: the
/// specification's table has none for a compiler bug.
const INTERNAL_ERROR: &str = "internal-error: ";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagBuf {
    rows: Vec<Vec<u8>>,
    errors: bool,
}

/// What a row says, for a test and a view: another place and what is said of
/// it, and the edits of a fix-it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub code: &'a str,
    pub severity: Severity,
    pub primary: Span,
    pub message: &'a str,
    pub labels: Vec<(Span, &'a str)>,
    pub fixes: Vec<Vec<(Span, &'a str)>>,
}

impl DiagBuf {
    /// The rows that a stage gives: their count, then each after its length
    /// (`write_rows` of `selfhost/src/diag/rows.hd`).
    pub fn read(r: &mut Reader<'_>) -> DiagBuf {
        let mut all = DiagBuf::default();
        for _ in 0..r.count() {
            let row = r.blob();
            all.errors |= severity(&mut after_code(row)) == Severity::Error;
            all.rows.push(row.to_vec());
        }
        all
    }

    /// Adds what a stage reads, the count and then the rows.
    pub fn write(&self, w: &mut Writer) {
        w.len_of(&self.rows);
        for row in &self.rows {
            w.bytes.extend_from_slice(row);
        }
    }

    pub fn error(&mut self, code: &Code, primary: Span, message: &str) {
        self.error_beside(code, primary, message, &[]);
    }

    /// An error with `labels`, each another place and what is said of it.
    pub fn error_beside(
        &mut self,
        code: &Code,
        primary: Span,
        message: &str,
        labels: &[(Span, &str)],
    ) {
        let place = |w: &mut Writer, at: Span| {
            w.u32(at.file.raw());
            w.u32(at.lo);
            w.u32(at.hi);
        };
        let mut w = Writer::default();
        w.str(code.as_str());
        w.u8(0);
        place(&mut w, primary);
        w.str(message);
        w.len_of(labels);
        for (at, message) in labels {
            place(&mut w, *at);
            w.str(message);
        }
        // No fix-it.
        w.u32(0);
        self.rows.push(w.bytes);
        self.errors = true;
    }

    /// Reports a failed check of the compiler's own work, a compiler bug:
    /// an error with no diagnostic code, its message led by
    /// [`INTERNAL_ERROR`]. The row keeps the internal `unsupported` code,
    /// which marks a stage that stopped, so every count of stopped
    /// stages still sees it; its report has no code.
    pub fn internal_error(&mut self, primary: Span, message: &str) {
        let text = format!("{INTERNAL_ERROR}{message}");
        self.error(&Code::UNSUPPORTED, primary, &text);
    }

    pub fn append(&mut self, other: &DiagBuf) {
        self.rows.extend_from_slice(&other.rows);
        self.errors |= other.errors;
    }

    /// The rows at the places `order`.
    #[must_use]
    pub fn chosen(&self, order: &[usize]) -> DiagBuf {
        DiagBuf {
            rows: order.iter().map(|k| self.rows[*k].clone()).collect(),
            errors: self.errors,
        }
    }

    /// Reads each row. cost: their bytes.
    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().map(|row| read(row))
    }

    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.errors
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

fn after_code(row: &[u8]) -> Reader<'_> {
    let mut r = Reader::new(row);
    let _ = r.str();
    r
}

fn severity(r: &mut Reader<'_>) -> Severity {
    if r.u8() == 0 {
        Severity::Error
    } else {
        Severity::Warning
    }
}

fn read(row: &[u8]) -> Row<'_> {
    fn placed<'a>(r: &mut Reader<'a>) -> Vec<(Span, &'a str)> {
        (0..r.count()).map(|_| (place(r), r.str())).collect()
    }
    fn place(r: &mut Reader<'_>) -> Span {
        Span {
            file: FileId::from_raw(r.u32()),
            lo: r.u32(),
            hi: r.u32(),
        }
    }
    let mut r = Reader::new(row);
    Row {
        code: r.str(),
        severity: severity(&mut r),
        primary: place(&mut r),
        message: r.str(),
        labels: placed(&mut r),
        fixes: (0..r.count())
            .map(|_| {
                let _ = (r.str(), r.u8());
                placed(&mut r)
            })
            .collect(),
    }
}

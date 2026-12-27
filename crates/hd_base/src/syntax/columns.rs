//! What the front stage gives of a file (`selfhost/src/syntax/columns.hd`):
//! its token and tree columns, each a list of numbers, what the lexer and the
//! parser report, and its skim, all in one list of bytes. Their order is in
//! `docs/compiler/syntax.md` §4.7.
//!
//! A build reads only the diagnostics and the skim ([`File`]): the other
//! columns are bytes that it hands to another instance of the stage.

use crate::diag::{Code, Diagnostic, DiagnosticFix, FixSafety, Severity};
use crate::wire::Reader;
use crate::{FileId, NodeIdx, Span};
use std::sync::Arc;

use crate::syntax::FileSkim;

/// How many columns a file has.
const COLUMNS: usize = 20;

/// The places of the columns that Rust reads.
const TOKEN_START: usize = 1;
const TOKEN_END: usize = 2;
const NODE_FIRST: usize = 13;
const NODE_LAST: usize = 14;
const DIAGNOSTICS: usize = 16;
const SKIM: usize = 19;

/// Columns that do not make a file: a stage bug, never a user error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnError(pub String);

impl std::fmt::Display for ColumnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a build keeps of a file's syntax.
#[derive(Clone, Debug)]
pub struct File {
    columns: Vec<u8>,
    /// What the lexer and the parser report.
    pub diagnostics: Vec<Diagnostic>,
    pub skim: Arc<FileSkim>,
}

impl File {
    /// The file of a text of `len` bytes, whose every column is in `columns`,
    /// each after its length in bytes (`file_columns` of
    /// `selfhost/src/syntax/columns.hd`).
    ///
    /// # Errors
    /// A missing column, and diagnostics or a skim that do not read.
    pub fn of(len: u32, columns: Vec<u8>) -> Result<File, ColumnError> {
        crate::syntax::work::lexed_bytes(len as usize);
        let all = split(&columns)
            .ok_or_else(|| ColumnError(format!("a file's columns that are not {COLUMNS}")))?;
        let skim = FileSkim::of_column(all[SKIM], len)
            .ok_or_else(|| ColumnError("a skim that is no text's".to_owned()))?;
        let diagnostics = decode_diagnostics(all[DIAGNOSTICS], len)?;
        Ok(File {
            columns,
            diagnostics,
            skim: Arc::new(skim),
        })
    }

    /// Adds the file, whose text is `source`, for an instance of the front
    /// stage that did not parse it (`read_file` of
    /// `selfhost/src/syntax/columns.hd`). cost: one copy.
    pub fn write(&self, source: &str, out: &mut Vec<u8>) {
        out.reserve(5 + source.len() + self.columns.len());
        out.extend_from_slice(&to_u32(source.len()).to_le_bytes());
        out.extend_from_slice(source.as_bytes());
        out.extend_from_slice(&self.columns);
    }

    /// The bytes of the text from the first token of `node` to its last;
    /// `None` for a node that holds none, or that the tree does not have.
    /// cost: O(1).
    #[must_use]
    pub fn node(&self, node: NodeIdx) -> Option<(u32, u32)> {
        let all = split(&self.columns)?;
        let at = |column: usize, k: u32| {
            let words = all[column].as_chunks::<4>().0;
            words.get(k as usize).map(|word| u32::from_le_bytes(*word))
        };
        Some((
            at(TOKEN_START, at(NODE_FIRST, node.raw())?)?,
            at(TOKEN_END, at(NODE_LAST, node.raw())?)?,
        ))
    }
}

/// The columns that `columns` holds.
fn split(columns: &[u8]) -> Option<[&[u8]; COLUMNS]> {
    let mut r = Reader::new(columns);
    let all = std::array::from_fn(|_| r.blob());
    (r.ok() && r.at_end()).then_some(all)
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The diagnostics a stage gives of a source of `source_len` bytes, from
/// one record list: a count, then per diagnostic its code's name, severity,
/// span, message and fixes. A code crosses by name, so a stage never depends
/// on the numbering, and each span is inside the source. cost: O(bytes), one
/// copy of each string.
///
/// # Errors
/// A list the encoding never makes.
pub fn decode_diagnostics(bytes: &[u8], source_len: u32) -> Result<Vec<Diagnostic>, ColumnError> {
    let mut r = Reader::new(bytes);
    let span = |r: &mut Reader<'_>| {
        let (lo, hi) = (r.u32(), r.u32());
        let file = FileId::from_raw(0);
        (lo <= hi && hi <= source_len).then_some(Span { file, lo, hi })
    };
    let fix = |r: &mut Reader<'_>| {
        Some(DiagnosticFix {
            message: r.str().to_owned(),
            safety: [FixSafety::Exact, FixSafety::Suggestion][usize::from(r.u8() != 0)],
            edits: (0..r.count())
                .map(|_| Some((span(r)?, r.str().to_owned())))
                .collect::<Option<_>>()?,
        })
    };
    let all: Option<Vec<_>> = (0..r.count())
        .map(|_| {
            Some(Diagnostic {
                code: Code::from_name(r.str())?,
                severity: [Severity::Error, Severity::Warning][usize::from(r.u8() != 0)],
                primary: span(&mut r)?,
                message: r.str().to_owned(),
                fixes: (0..r.count()).map(|_| fix(&mut r)).collect::<Option<_>>()?,
            })
        })
        .collect();
    all.filter(|_| r.ok() && r.at_end())
        .ok_or_else(|| ColumnError("a stage's diagnostics do not read".to_owned()))
}

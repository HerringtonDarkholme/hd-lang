//! What the front stage gives of a file (`selfhost/src/syntax/columns.hd`):
//! its token and tree columns, each a list of numbers, what the lexer and the
//! parser report, and its skim. A stage gives each column through its package
//! host trait, which lends it to the provider for one call
//! (`module.host.package.native-references`); the provider puts it here
//! ([`Columns::put`]). The tags and element types are in
//! `crates/hd_syntax/DESIGN.md` §4.7.
//!
//! A build reads only the diagnostics and the skim ([`File`]): the other
//! columns are bytes that it hands to another instance of the stage. A tool
//! and a test read all of them, as a [`Syntax`].
//!
//! The stage gives every column, or none, which declines the file.

use hd_base::wire::Reader;
use hd_base::{FileId, NodeIdx, Span, TokenIdx};
use hd_diag::{Code, Diagnostic, DiagnosticFix, FixSafety, Severity};
use std::sync::Arc;

use crate::{
    CommentKind, FileSkim, GreenTree, Lexed, LineFlags, Parse, SyntaxKind, TokenBuf, TokenKind,
};

/// A column's tag: the number a stage gives it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Tag {
    /// `TokenBuf::kind`, one `u8` per token.
    TokKind = 1,
    TokStart,
    TokEnd,
    LineFirst,
    LineStart,
    LineTok,
    /// `TokenBuf::line_indent`, one `u16` per line.
    LineIndent,
    /// `TokenBuf::line_flags`, one `u8` per line.
    LineFlags,
    ComStart,
    ComEnd,
    /// `TokenBuf::com_kind`, one `u8` per comment.
    ComKind,
    Resync,
    /// The lexer's diagnostics, one record list of `u8`
    /// ([`decode_diagnostics`]).
    LexDiagnostics,
    /// `GreenTree::kind`, one `u16` per node.
    NodeKind,
    NodeFirst,
    NodeLast,
    NodeLen,
    /// The parse's diagnostics, the lexer's included (`Parse::diagnostics`).
    ParseDiagnostics,
    Broken,
    Whole,
    /// The file's skim ([`FileSkim::read`]).
    Skim,
}

const TAGS: usize = Tag::Skim as usize + 1;

/// Every tag, at its number less one.
pub const ALL_TAGS: [Tag; TAGS - 1] = [
    Tag::TokKind,
    Tag::TokStart,
    Tag::TokEnd,
    Tag::LineFirst,
    Tag::LineStart,
    Tag::LineTok,
    Tag::LineIndent,
    Tag::LineFlags,
    Tag::ComStart,
    Tag::ComEnd,
    Tag::ComKind,
    Tag::Resync,
    Tag::LexDiagnostics,
    Tag::NodeKind,
    Tag::NodeFirst,
    Tag::NodeLast,
    Tag::NodeLen,
    Tag::ParseDiagnostics,
    Tag::Broken,
    Tag::Whole,
    Tag::Skim,
];

const _: () = {
    let mut i = 0;
    while i < ALL_TAGS.len() {
        assert!(ALL_TAGS[i] as usize == i + 1);
        i += 1;
    }
};

impl Tag {
    /// The tag numbered `n`.
    #[must_use]
    pub fn of(n: u32) -> Option<Tag> {
        ALL_TAGS.get((n as usize).wrapping_sub(1)).copied()
    }

    /// The bytes per element of its column: 1, 2 or 4.
    #[must_use]
    pub fn width(self) -> usize {
        match self {
            Tag::TokKind
            | Tag::LineFlags
            | Tag::ComKind
            | Tag::LexDiagnostics
            | Tag::ParseDiagnostics
            | Tag::Skim => 1,
            Tag::LineIndent | Tag::NodeKind => 2,
            _ => 4,
        }
    }
}

/// One column as a stage lends it: a list of `u8`, `u16` or `u32`, by
/// its tag's [`Tag::width`].
#[derive(Clone, Copy, Debug)]
pub enum Column<'a> {
    Bytes(&'a [u8]),
    Halves(&'a [u16]),
    Words(&'a [u32]),
}

impl Column<'_> {
    /// Its size in bytes.
    #[must_use]
    pub fn bytes(self) -> usize {
        self.len() * self.width()
    }

    fn width(self) -> usize {
        match self {
            Column::Bytes(_) => 1,
            Column::Halves(_) => 2,
            Column::Words(_) => 4,
        }
    }

    fn len(self) -> usize {
        match self {
            Column::Bytes(v) => v.len(),
            Column::Halves(v) => v.len(),
            Column::Words(v) => v.len(),
        }
    }
}

/// Columns that do not make a syntax: a stage bug, never a user error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnError(pub String);

impl std::fmt::Display for ColumnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn bad<T>(message: impl Into<String>) -> Result<T, ColumnError> {
    Err(ColumnError(message.into()))
}

/// A stage's output columns as they arrive, in the order of their tags: for
/// each its length in bytes and its elements, little-endian, as another
/// instance of the stage reads them. An element's meaning is checked only by
/// what reads it ([`Self::file`], [`Self::finish`]).
pub struct Columns {
    /// The length of the text.
    len: u32,
    told: Vec<u8>,
    given: usize,
}

impl Columns {
    /// No column yet, for the stage's output on `source`.
    #[must_use]
    pub fn new(source: &[u8]) -> Columns {
        Columns {
            len: to_u32(source.len()),
            told: Vec::new(),
            given: 0,
        }
    }

    /// Adds column `tag`, `values`. cost: O(elements), one copy.
    ///
    /// # Errors
    /// A column that is not the next one, or of the wrong element type.
    pub fn put(&mut self, tag: Tag, values: Column<'_>) -> Result<(), ColumnError> {
        if values.width() != tag.width() {
            return bad(format!(
                "stage column {tag:?} of {}-byte elements; it takes {}-byte ones",
                values.width(),
                tag.width()
            ));
        }
        self.given += 1;
        if tag as usize != self.given {
            return bad(format!("the stage gave {tag:?} as column {}", self.given));
        }
        let told = &mut self.told;
        told.reserve(4 + values.bytes());
        told.extend_from_slice(&to_u32(values.bytes()).to_le_bytes());
        match values {
            Column::Bytes(v) => told.extend_from_slice(v),
            Column::Halves(v) => told.extend(v.iter().flat_map(|h| h.to_le_bytes())),
            Column::Words(v) => told.extend(v.iter().flat_map(|w| w.to_le_bytes())),
        }
        Ok(())
    }

    /// The file, or `None` when the stage gave none.
    ///
    /// # Errors
    /// [`File::of`]'s.
    pub fn file(self) -> Result<Option<File>, ColumnError> {
        (self.given != 0)
            .then(|| File::of(self.len, self.told))
            .transpose()
    }

    /// Every column of the file, or `None` when the stage gave none. cost:
    /// two copies of each column.
    ///
    /// # Errors
    /// [`File::of`]'s, columns of different lengths, and an element out of
    /// its range.
    pub fn finish(self) -> Result<Option<Syntax>, ColumnError> {
        self.file()?.map(|file| file.syntax()).transpose()
    }

    /// The tokens alone, from a stage that lexes a text and parses nothing.
    ///
    /// # Errors
    /// As [`Self::finish`].
    pub fn finish_tokens(self) -> Result<Lexed, ColumnError> {
        crate::work::lexed_bytes(self.len as usize);
        lexed(
            self.len,
            &split::<{ Tag::LexDiagnostics as usize }>(&self.told)?,
        )
    }
}

/// What a build keeps of a file's syntax.
#[derive(Clone, Debug)]
pub struct File {
    len: u32,
    columns: Vec<u8>,
    /// What the lexer and the parser report.
    pub diagnostics: Vec<Diagnostic>,
    pub skim: Arc<FileSkim>,
}

impl File {
    /// The file of a text of `len` bytes, whose every column is in `columns`,
    /// by tag, each after its length in bytes (`file_columns` of
    /// `selfhost/src/syntax/columns.hd`).
    ///
    /// # Errors
    /// A missing column, and diagnostics or a skim that do not read.
    pub fn of(len: u32, columns: Vec<u8>) -> Result<File, ColumnError> {
        crate::work::lexed_bytes(len as usize);
        let all = split::<{ ALL_TAGS.len() }>(&columns)?;
        let skim = FileSkim::of_column(all[Tag::Skim as usize - 1], len)
            .ok_or_else(|| ColumnError("a skim that is no text's".to_owned()))?;
        let diagnostics = decode_diagnostics(all[Tag::ParseDiagnostics as usize - 1], len)?;
        Ok(File {
            len,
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

    /// Every column, read.
    fn syntax(&self) -> Result<Syntax, ColumnError> {
        let all = split::<{ ALL_TAGS.len() }>(&self.columns)?;
        let [.., kind, first, last, subtree, _, broken, whole, _] = all;
        let lexed = lexed(self.len, &all[..Tag::LexDiagnostics as usize])?;
        let n = lexed.tokens.len();
        let token = |v: u32| ((v as usize) < n || v == u32::MAX).then(|| TokenIdx::from_raw(v));
        let kind = column(Tag::NodeKind, kind, |v| {
            SYNTAX_KINDS.get(v as usize).copied()
        })?;
        let nodes = kind.len();
        let first = column(Tag::NodeFirst, first, token)?;
        let last = column(Tag::NodeLast, last, token)?;
        // A subtree's length counts the node and stays inside the tree;
        // with each node at an index below `nodes`, every walk stays in
        // bounds.
        let mut at = 0;
        let subtree = column(Tag::NodeLen, subtree, |v| {
            at += 1;
            (v >= 1 && at - 1 + v as usize <= nodes).then_some(v)
        })?;
        same_length(&[nodes, first.len(), last.len(), subtree.len()])?;
        if kind.first() != Some(&SyntaxKind::Root) || subtree[0] as usize != nodes {
            return bad("stage tree has no root spanning every node");
        }
        let node = |v: u32| ((v as usize) < nodes).then(|| NodeIdx::from_raw(v));
        Ok(Syntax {
            lexed,
            skim: Arc::clone(&self.skim),
            green: GreenTree::from_columns(kind, first, last, subtree),
            diagnostics: self.diagnostics.clone(),
            broken: column(Tag::Broken, broken, node)?,
            whole: column(Tag::Whole, whole, node)?,
        })
    }
}

/// A file's lexer output and its parser's, for a tool or a test.
#[derive(Clone, Debug)]
pub struct Syntax {
    pub lexed: Lexed,
    pub skim: Arc<FileSkim>,
    green: GreenTree,
    diagnostics: Vec<Diagnostic>,
    broken: Vec<NodeIdx>,
    whole: Vec<NodeIdx>,
}

impl Syntax {
    /// The parse these columns describe.
    #[must_use]
    pub fn into_parse(self) -> Parse {
        Parse::from_parts(
            self.lexed.tokens,
            self.green,
            self.diagnostics,
            self.broken,
            self.whole,
        )
    }
}

/// The `N` columns that `told` holds, by tag.
fn split<const N: usize>(told: &[u8]) -> Result<[&[u8]; N], ColumnError> {
    let mut r = Reader::new(told);
    let all = std::array::from_fn(|_| r.blob());
    if !(r.ok() && r.at_end()) {
        return bad(format!("a stage's columns that are not {N}"));
    }
    Ok(all)
}

/// The tokens of a text of `len` bytes from their columns, by tag.
fn lexed(len: u32, columns: &[&[u8]]) -> Result<Lexed, ColumnError> {
    let of = |tag: Tag| columns[tag as usize - 1];
    let offsets = |tag| column(tag, of(tag), |v| (v <= len).then_some(v));
    let raw = |tag| column(tag, of(tag), Some);
    let kind = column(Tag::TokKind, of(Tag::TokKind), |v| {
        TOKEN_KINDS.get(v as usize).copied()
    })?;
    let n = kind.len();
    let tokens = TokenBuf {
        start: offsets(Tag::TokStart)?,
        end: offsets(Tag::TokEnd)?,
        line_first: raw(Tag::LineFirst)?,
        line_start: offsets(Tag::LineStart)?,
        line_tok: column(Tag::LineTok, of(Tag::LineTok), |v| {
            ((v as usize) < n || v == u32::MAX).then(|| TokenIdx::from_raw(v))
        })?,
        line_indent: column(Tag::LineIndent, of(Tag::LineIndent), |v| {
            u16::try_from(v).ok()
        })?,
        line_flags: column(Tag::LineFlags, of(Tag::LineFlags), |v| {
            u8::try_from(v).ok().map(LineFlags)
        })?,
        com_start: offsets(Tag::ComStart)?,
        com_end: offsets(Tag::ComEnd)?,
        com_kind: column(Tag::ComKind, of(Tag::ComKind), |v| match v {
            0 => Some(CommentKind::Plain),
            1 => Some(CommentKind::Doc),
            2 => Some(CommentKind::ModuleDoc),
            _ => None,
        })?,
        resync: column(Tag::Resync, of(Tag::Resync), |v| {
            ((v as usize) < n.max(1)).then_some(v)
        })?,
        kind,
    };
    let t = &tokens;
    same_length(&[n, t.start.len(), t.end.len()])?;
    same_length(&[
        t.line_start.len(),
        t.line_tok.len(),
        t.line_indent.len(),
        t.line_flags.len(),
    ])?;
    same_length(&[t.com_start.len(), t.com_end.len(), t.com_kind.len()])?;
    if t.line_first.len() > n.div_ceil(32) {
        return bad("stage line_first bitset longer than the tokens");
    }
    Ok(Lexed {
        tokens,
        diagnostics: decode_diagnostics(of(Tag::LexDiagnostics), len)?,
    })
}

fn same_length(columns: &[usize]) -> Result<(), ColumnError> {
    if columns.windows(2).any(|pair| pair[0] != pair[1]) {
        return bad("stage columns of different lengths");
    }
    Ok(())
}

/// The elements of a column, `bytes`, each converted and checked by `item`.
/// cost: O(elements), one copy.
fn column<T>(
    tag: Tag,
    bytes: &[u8],
    mut item: impl FnMut(u32) -> Option<T>,
) -> Result<Vec<T>, ColumnError> {
    let width = tag.width();
    if !bytes.len().is_multiple_of(width) {
        return bad(format!("part of an element in column {tag:?}"));
    }
    let mut out = Vec::with_capacity(bytes.len() / width);
    for (i, element) in bytes.chunks_exact(width).enumerate() {
        let value = element.iter().rev().fold(0, |v, b| v << 8 | u32::from(*b));
        let Some(value) = item(value) else {
            return bad(format!("stage column {tag:?} element {i} out of range"));
        };
        out.push(value);
    }
    Ok(out)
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

// ------------------------------------------------------- the kind tables

/// Every [`TokenKind`], at its discriminant, so a stage's number converts
/// with one bounds-checked load and no `unsafe`.
#[allow(clippy::enum_glob_use)]
const TOKEN_KINDS: [TokenKind; 91] = {
    use TokenKind::*;
    [
        Error,
        Ident,
        RawIdent,
        Placeholder,
        Number,
        String,
        Char,
        Lifetime,
        LParen,
        RParen,
        LBracket,
        RBracket,
        LBrace,
        RBrace,
        Comma,
        Dot,
        Colon,
        Semicolon,
        Plus,
        Minus,
        Star,
        Slash,
        Percent,
        StarStar,
        Amp,
        Pipe,
        Caret,
        Tilde,
        Shl,
        Shr,
        AndAnd,
        OrOr,
        PipeGt,
        Eq,
        EqEq,
        NotEq,
        Lt,
        LtEq,
        Gt,
        GtEq,
        ColonEq,
        Arrow,
        FatArrow,
        Question,
        Bang,
        Dollar,
        At,
        Ellipsis,
        ColonColon,
        PlusEq,
        MinusEq,
        StarEq,
        SlashEq,
        PercentEq,
        AmpEq,
        PipeEq,
        CaretEq,
        ShlEq,
        ShrEq,
        DotDot,
        DotDotEq,
        StrHead,
        StrMid,
        StrTail,
        FormatSpec,
        KwSelfType,
        KwBreak,
        KwContinue,
        KwDyn,
        KwElse,
        KwEnum,
        KwFalse,
        KwFn,
        KwFor,
        KwIf,
        KwImpl,
        KwIn,
        KwIs,
        KwLet,
        KwMatch,
        KwMut,
        KwPass,
        KwPub,
        KwReturn,
        KwSelfValue,
        KwStruct,
        KwTests,
        KwTrait,
        KwTrue,
        KwType,
        KwWhile,
    ]
};

const _: () = {
    let mut i = 0;
    while i < TOKEN_KINDS.len() {
        assert!(TOKEN_KINDS[i] as usize == i);
        i += 1;
    }
};

/// Every [`SyntaxKind`], at its discriminant.
const SYNTAX_KINDS: [SyntaxKind; SYNTAX_KIND_COUNT] = crate::green::ALL_SYNTAX_KINDS;
const SYNTAX_KIND_COUNT: usize = SyntaxKind::Error as usize + 1;

const _: () = {
    let mut i = 0;
    while i < SYNTAX_KINDS.len() {
        assert!(SYNTAX_KINDS[i] as usize == i);
        i += 1;
    }
};

//! The syntax stage's columns (#3389): what a ported syntax stage, an hd
//! program under Wasmtime (`hd_driver::selfhost`), hands back. They are
//! the Rust stage's own columns, each a list of numbers, so building
//! [`TokenBuf`] and [`GreenTree`] from them is one copy per column,
//! checked as it is copied, and no decoding per token or node. A stage
//! gives each column through its package host trait, which lends it to
//! the provider for one call (`module.host.package.native-references`);
//! the provider puts it here ([`Columns::put`]). The tags and element
//! types are in `crates/hd_syntax/DESIGN.md` §4.7.
//!
//! The stage gives every column, and they make the whole [`Parse`], or
//! none, which declines the file.

use hd_base::{FileId, NodeIdx, Span, TokenIdx};
use hd_diag::{Code, Diagnostic, DiagnosticFix, FixSafety, Severity};

use crate::{
    CommentKind, GreenTree, HeaderSkeleton, Lexed, LineFlags, Parse, SyntaxKind, TokenBuf,
    TokenKind,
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
    /// ([`encode_diagnostics`]).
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
    /// The file's skeleton (`HeaderSkeleton::of_column`).
    Skeleton,
}

const TAGS: usize = Tag::Skeleton as usize + 1;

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
    Tag::Skeleton,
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
            | Tag::ParseDiagnostics => 1,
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

/// An owned [`Column`], as [`export`] makes for a test stage to give
/// back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owned {
    Bytes(Vec<u8>),
    Halves(Vec<u16>),
    Words(Vec<u32>),
}

impl Owned {
    #[must_use]
    pub fn column(&self) -> Column<'_> {
        match self {
            Owned::Bytes(v) => Column::Bytes(v),
            Owned::Halves(v) => Column::Halves(v),
            Owned::Words(v) => Column::Words(v),
        }
    }
}

/// What the syntax stage gave back: the lexer's output and the parser's.
#[derive(Clone, Debug)]
pub struct Syntax {
    pub lexed: Lexed,
    pub skeleton: HeaderSkeleton,
    green: GreenTree,
    diagnostics: Vec<Diagnostic>,
    broken: Vec<NodeIdx>,
    whole: Vec<NodeIdx>,
}

impl Syntax {
    /// [`write_file`] of this syntax of `source`.
    pub fn write_file(&self, source: &str, out: &mut Vec<u8>) {
        let nodes = [&self.broken[..], &self.whole];
        write_file(source, &self.lexed.tokens, &self.green, nodes, out);
    }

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

/// A syntax stage's output columns as they arrive, one at a time, from a
/// ported stage's calls, which lend each column for one call
/// (`hd_command`'s stage provider). Each column
/// is copied once, from its little-endian bytes, into the type the Rust
/// stage keeps it in, and each element checked on its own as it is
/// copied; what one column says of another, as a token index, is checked
/// once all have arrived ([`Self::finish`]).
pub struct Columns {
    len: u32,
    put: [bool; TAGS],
    tokens: TokenBuf,
    lex_diagnostics: Vec<Diagnostic>,
    node_kind: Vec<SyntaxKind>,
    node_first: Vec<TokenIdx>,
    node_last: Vec<TokenIdx>,
    node_len: Vec<u32>,
    parse_diagnostics: Vec<Diagnostic>,
    broken: Vec<NodeIdx>,
    whole: Vec<NodeIdx>,
    skeleton: HeaderSkeleton,
}

impl Columns {
    /// No column yet, for the stage's output on `source`.
    #[must_use]
    pub fn new(source: &[u8]) -> Columns {
        Columns::of_len(to_u32(source.len()))
    }

    fn of_len(len: u32) -> Columns {
        Columns {
            len,
            put: [false; TAGS],
            tokens: TokenBuf::default(),
            lex_diagnostics: Vec::new(),
            node_kind: Vec::new(),
            node_first: Vec::new(),
            node_last: Vec::new(),
            node_len: Vec::new(),
            parse_diagnostics: Vec::new(),
            broken: Vec::new(),
            whole: Vec::new(),
            skeleton: HeaderSkeleton::default(),
        }
    }

    /// Copies column `tag` from `values`. cost: O(elements), one copy.
    ///
    /// # Errors
    /// A column given twice, of the wrong element type, or with an
    /// element out of range.
    pub fn put(&mut self, tag: Tag, values: Column<'_>) -> Result<(), ColumnError> {
        if std::mem::replace(&mut self.put[tag as usize], true) {
            return bad(format!("stage column {tag:?} twice"));
        }
        let len = self.len;
        let offset = |v: u32| Some(v).filter(|v| *v <= len);
        let raw = Some;
        let token = |v: u32| Some(TokenIdx::from_raw(v));
        let node = |v: u32| Some(NodeIdx::from_raw(v));
        let t = &mut self.tokens;
        match tag {
            Tag::TokKind => {
                t.kind = column(tag, values, |v| TOKEN_KINDS.get(v as usize).copied())?;
            }
            Tag::TokStart => t.start = column(tag, values, offset)?,
            Tag::TokEnd => t.end = column(tag, values, offset)?,
            Tag::LineFirst => t.line_first = column(tag, values, raw)?,
            Tag::LineStart => t.line_start = column(tag, values, offset)?,
            Tag::LineTok => t.line_tok = column(tag, values, token)?,
            // A `u16` column's elements are below 2^16.
            Tag::LineIndent => t.line_indent = column(tag, values, |v| u16::try_from(v).ok())?,
            Tag::LineFlags => {
                t.line_flags = column(tag, values, |v| u8::try_from(v).ok().map(LineFlags))?;
            }
            Tag::ComStart => t.com_start = column(tag, values, offset)?,
            Tag::ComEnd => t.com_end = column(tag, values, offset)?,
            Tag::ComKind => {
                t.com_kind = column(tag, values, |v| match v {
                    0 => Some(CommentKind::Plain),
                    1 => Some(CommentKind::Doc),
                    2 => Some(CommentKind::ModuleDoc),
                    _ => None,
                })?;
            }
            Tag::Resync => t.resync = column(tag, values, raw)?,
            Tag::LexDiagnostics => self.lex_diagnostics = records(tag, values, len)?,
            Tag::NodeKind => {
                self.node_kind = column(tag, values, |v| SYNTAX_KINDS.get(v as usize).copied())?;
            }
            Tag::NodeFirst => self.node_first = column(tag, values, token)?,
            Tag::NodeLast => self.node_last = column(tag, values, token)?,
            Tag::NodeLen => self.node_len = column(tag, values, raw)?,
            Tag::ParseDiagnostics => self.parse_diagnostics = records(tag, values, len)?,
            Tag::Broken => self.broken = column(tag, values, node)?,
            Tag::Whole => self.whole = column(tag, values, node)?,
            Tag::Skeleton => {
                let words = column(tag, values, raw)?;
                self.skeleton = HeaderSkeleton::of_column(&words, len)
                    .ok_or_else(|| ColumnError("a skeleton that is no text's".to_owned()))?;
            }
        }
        Ok(())
    }

    /// [`Self::put`] of a column's little-endian bytes. cost: one copy, and
    /// one more of a column of wider elements.
    fn put_bytes(&mut self, tag: Tag, bytes: &[u8]) -> Result<(), ColumnError> {
        if !bytes.len().is_multiple_of(tag.width()) {
            return bad(format!("part of an element in column {tag:?}"));
        }
        match tag.width() {
            1 => self.put(tag, Column::Bytes(bytes)),
            2 => {
                let (halves, _) = bytes.as_chunks::<2>();
                let halves: Vec<u16> = halves.iter().map(|b| u16::from_le_bytes(*b)).collect();
                self.put(tag, Column::Halves(&halves))
            }
            _ => {
                let (words, _) = bytes.as_chunks::<4>();
                let words: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
                self.put(tag, Column::Words(&words))
            }
        }
    }

    /// The tokens alone, from a stage that lexes a text and parses nothing.
    /// cost: as [`Self::finish`].
    ///
    /// # Errors
    /// As [`Self::finish`], and a column past the tokens'.
    pub fn finish_tokens(self) -> Result<Lexed, ColumnError> {
        crate::work::lexed_bytes(self.len as usize);
        for (tag, put) in ALL_TAGS.iter().zip(&self.put[1..]) {
            let token = (*tag as usize) <= Tag::LexDiagnostics as usize;
            if token != *put {
                let gave = if token { "no" } else { "an extra" };
                return bad(format!("the stage gave {gave} {tag:?} column"));
            }
        }
        self.check_tokens()?;
        Ok(Lexed {
            tokens: self.tokens,
            diagnostics: self.lex_diagnostics,
        })
    }

    /// The tokens and the skeleton, from a program that lexes and skims a
    /// text and parses nothing. cost: as [`Self::finish`].
    fn finish_skimmed(mut self) -> Result<(Lexed, HeaderSkeleton), ColumnError> {
        if !std::mem::take(&mut self.put[Tag::Skeleton as usize]) {
            return bad("the stage gave no Skeleton column");
        }
        let mut skeleton = std::mem::take(&mut self.skeleton);
        let lexed = self.finish_tokens()?;
        skeleton.broken = !lexed.diagnostics.is_empty();
        Ok((lexed, skeleton))
    }

    /// Checks what one token column says of another.
    fn check_tokens(&self) -> Result<(), ColumnError> {
        let t = &self.tokens;
        let n = t.kind.len();
        token_indices(&t.line_tok, n, "LineTok")?;
        if let Some(i) = t.resync.iter().position(|r| (*r as usize) >= n.max(1)) {
            return bad(format!("stage column Resync element {i} out of range"));
        }
        if t.start.len() != n || t.end.len() != n {
            return bad("stage token columns of different lengths");
        }
        let lines = t.line_start.len();
        if t.line_tok.len() != lines || t.line_indent.len() != lines || t.line_flags.len() != lines
        {
            return bad("stage line columns of different lengths");
        }
        if t.line_first.len() > n.div_ceil(32) {
            return bad("stage line_first bitset longer than the tokens");
        }
        if t.com_end.len() != t.com_start.len() || t.com_kind.len() != t.com_start.len() {
            return bad("stage comment columns of different lengths");
        }
        Ok(())
    }

    /// The stage's syntax from its columns, or `None` when it gave none,
    /// which declines the file. cost: one read of each column that
    /// indexes another; nothing is copied.
    ///
    /// # Errors
    /// A missing column, columns of different lengths, or an index past
    /// the column it indexes.
    pub fn finish(self) -> Result<Option<Syntax>, ColumnError> {
        if self.put.iter().all(|p| !p) {
            return Ok(None);
        }
        crate::work::lexed_bytes(self.len as usize);
        if let Some(tag) = ALL_TAGS.iter().find(|t| !self.put[**t as usize]) {
            return bad(format!("the stage gave no {tag:?} column"));
        }
        self.check_tokens()?;
        let lexed = Lexed {
            tokens: self.tokens,
            diagnostics: self.lex_diagnostics,
        };
        let nodes = self.node_kind.len();
        let n = lexed.tokens.len();
        let tokens = |v: &[TokenIdx], what: &str| token_indices(v, n, what);
        tokens(&self.node_first, "NodeFirst")?;
        tokens(&self.node_last, "NodeLast")?;
        if self.node_first.len() != nodes
            || self.node_last.len() != nodes
            || self.node_len.len() != nodes
        {
            return bad("stage tree columns of different lengths");
        }
        // A subtree's length counts the node and stays inside the tree;
        // with each node at an index below `nodes`, every walk stays in
        // bounds.
        if let Some(i) = (self.node_len.iter().enumerate())
            .position(|(at, v)| *v < 1 || at + *v as usize > nodes)
        {
            return bad(format!("stage column NodeLen element {i} out of range"));
        }
        if nodes == 0 || self.node_kind[0] != SyntaxKind::Root || self.node_len[0] as usize != nodes
        {
            return bad("stage tree has no root spanning every node");
        }
        let nodes_of =
            |v: &[NodeIdx], what: &str| match v.iter().position(|i| i.raw() as usize >= nodes) {
                Some(i) => bad(format!("stage column {what} element {i} out of range")),
                None => Ok(()),
            };
        nodes_of(&self.broken, "Broken")?;
        nodes_of(&self.whole, "Whole")?;
        let mut skeleton = self.skeleton;
        skeleton.broken = !lexed.diagnostics.is_empty();
        Ok(Some(Syntax {
            lexed,
            skeleton,
            green: GreenTree::from_columns(
                self.node_kind,
                self.node_first,
                self.node_last,
                self.node_len,
            ),
            diagnostics: self.parse_diagnostics,
            broken: self.broken,
            whole: self.whole,
        }))
    }
}

/// A source file that `selfhost/src/bin/columns.hd` lexed.
#[derive(Clone, Debug)]
pub struct LexedFile<'a> {
    /// Its path, as the program was given it.
    pub path: &'a str,
    pub lexed: Lexed,
    /// Its `source_hash` says which text the file held.
    pub skeleton: HeaderSkeleton,
}

/// The files that `selfhost/src/bin/columns.hd` wrote to `bytes`, whose
/// comment gives the form. cost: O(bytes), one copy of each column, and one
/// more of a column of wider elements.
///
/// # Errors
/// Bytes that program never writes.
pub fn read_files(bytes: &[u8]) -> Result<Vec<LexedFile<'_>>, ColumnError> {
    let mut r = hd_base::wire::Reader::new(bytes);
    let mut files = Vec::new();
    for _ in 0..r.count() {
        let path = r.str();
        let mut columns = Columns::of_len(r.u32());
        for tag in ALL_TAGS {
            if tag as usize > Tag::LexDiagnostics as usize && tag != Tag::Skeleton {
                continue;
            }
            columns.put_bytes(tag, r.blob())?;
        }
        let (lexed, skeleton) = columns.finish_skimmed()?;
        files.push(LexedFile {
            path,
            lexed,
            skeleton,
        });
    }
    if r.ok() && r.at_end() {
        Ok(files)
    } else {
        bad("a file of columns that ends early or late")
    }
}

/// The syntax of the text `source`, which an instance of the front stage
/// parsed for a job of its own and gives back for the others: every column,
/// by tag (`selfhost/src/syntax/columns.hd`'s `file_columns`). cost: as
/// [`read_files`].
///
/// # Errors
/// Columns that make no syntax.
pub fn read_file(source: &[u8], bytes: &[u8]) -> Result<Syntax, ColumnError> {
    let mut r = hd_base::wire::Reader::new(bytes);
    let mut columns = Columns::new(source);
    for tag in ALL_TAGS {
        columns.put_bytes(tag, r.blob())?;
    }
    if !(r.ok() && r.at_end()) {
        return bad("a file's columns that end early or late");
    }
    let syntax = columns.finish()?;
    // ruled out: a syntax of no column; every one was put.
    syntax.ok_or_else(|| ColumnError("a file without columns".to_owned()))
}

/// The parse of `source`, for an instance of the front stage that did not
/// parse it: the text, the token and tree columns and the broken nodes
/// (`selfhost/src/syntax/columns.hd`'s `read_file`), added to `out`. cost:
/// one copy of each column.
pub fn write_file(
    source: &str,
    tokens: &TokenBuf,
    tree: &GreenTree,
    [broken, whole]: [&[NodeIdx]; 2],
    out: &mut Vec<u8>,
) {
    fn words(out: &mut Vec<u8>, column: &[u32]) {
        raw(out, column, |v| v);
    }
    fn raw<T: Copy>(out: &mut Vec<u8>, column: &[T], raw: impl Fn(T) -> u32) {
        out.extend_from_slice(&to_u32(column.len() * 4).to_le_bytes());
        out.extend(column.iter().flat_map(|v| raw(*v).to_le_bytes()));
    }
    fn halves(out: &mut Vec<u8>, len: usize, column: impl Iterator<Item = u16>) {
        out.extend_from_slice(&to_u32(len * 2).to_le_bytes());
        out.extend(column.flat_map(u16::to_le_bytes));
    }
    fn bytes(out: &mut Vec<u8>, len: usize, column: impl Iterator<Item = u8>) {
        out.extend_from_slice(&to_u32(len).to_le_bytes());
        out.extend(column);
    }
    let (kind, first, last, len) = tree.columns();
    let t = tokens;
    out.reserve(source.len() + t.kind.len() * 10 + kind.len() * 14 + t.line_start.len() * 12);
    bytes(out, source.len(), source.bytes());
    bytes(out, t.kind.len(), t.kind.iter().map(|k| *k as u8));
    words(out, &t.start);
    words(out, &t.end);
    words(out, &t.line_first);
    words(out, &t.line_start);
    raw(out, &t.line_tok, TokenIdx::raw);
    halves(out, t.line_indent.len(), t.line_indent.iter().copied());
    bytes(out, t.line_flags.len(), t.line_flags.iter().map(|f| f.0));
    words(out, &t.com_start);
    words(out, &t.com_end);
    bytes(out, t.com_kind.len(), t.com_kind.iter().map(|k| *k as u8));
    words(out, &t.resync);
    halves(out, kind.len(), kind.iter().map(|k| *k as u16));
    raw(out, first, TokenIdx::raw);
    raw(out, last, TokenIdx::raw);
    words(out, len);
    raw(out, broken, NodeIdx::raw);
    raw(out, whole, NodeIdx::raw);
}

/// One column copy: `column`, whose elements are `width` bytes, each
/// converted and checked by `item` as it is copied. cost: O(elements),
/// one copy.
fn column<T>(
    tag: Tag,
    column: Column<'_>,
    mut item: impl FnMut(u32) -> Option<T>,
) -> Result<Vec<T>, ColumnError> {
    if column.width() != tag.width() {
        return bad(format!(
            "stage column {tag:?} of {}-byte elements; it takes {}-byte ones",
            column.width(),
            tag.width()
        ));
    }
    crate::work::column_copy(column.len() * column.width());
    let mut out = Vec::with_capacity(column.len());
    let mut push = |i: usize, v: u32| match item(v) {
        Some(v) => {
            out.push(v);
            Ok(())
        }
        None => bad(format!("stage column {tag:?} element {i} out of range")),
    };
    match column {
        Column::Bytes(v) => v
            .iter()
            .enumerate()
            .try_for_each(|(i, b)| push(i, u32::from(*b)))?,
        Column::Halves(v) => v
            .iter()
            .enumerate()
            .try_for_each(|(i, h)| push(i, u32::from(*h)))?,
        Column::Words(v) => v.iter().enumerate().try_for_each(|(i, w)| push(i, *w))?,
    }
    Ok(out)
}

/// Refuses column `what` unless each element is a token of `n`, or none.
fn token_indices(v: &[TokenIdx], n: usize, what: &str) -> Result<(), ColumnError> {
    match v.iter().position(|v| token_or_none(v.raw(), n).is_none()) {
        Some(i) => bad(format!("stage column {what} element {i} out of range")),
        None => Ok(()),
    }
}

/// A token index below `n`, or the `NONE` sentinel (`u32::MAX`).
fn token_or_none(v: u32, n: usize) -> Option<u32> {
    ((v as usize) < n || v == u32::MAX).then_some(v)
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The diagnostics a stage gives of a source of `source_len` bytes, from
/// one record list ([`encode_diagnostics`]).
///
/// # Errors
/// A list the encoding never makes.
pub fn decode_diagnostics(list: &[u8], source_len: u32) -> Result<Vec<Diagnostic>, ColumnError> {
    records(Tag::ParseDiagnostics, Column::Bytes(list), source_len)
}

/// A record list column ([`encode_diagnostics`]), each span inside the
/// source. cost: O(bytes), one copy of each string.
fn records(tag: Tag, values: Column<'_>, source_len: u32) -> Result<Vec<Diagnostic>, ColumnError> {
    let Column::Bytes(bytes) = values else {
        return bad(format!(
            "stage column {tag:?} of {}-byte elements; it takes bytes",
            values.width()
        ));
    };
    crate::work::column_copy(bytes.len());
    let mut r = Reader { bytes, at: 0 };
    let count = r.u32()? as usize;
    // Each record takes at least 21 bytes, which bounds a lying count.
    if count > bytes.len() / 21 {
        return bad("a stage diagnostic count larger than its records");
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let name = r.str()?;
        let Some(code) = Code::from_name(&name) else {
            return bad(format!("unknown diagnostic code `{name}` from a stage"));
        };
        let severity = match r.u8()? {
            0 => Severity::Error,
            1 => Severity::Warning,
            s => return bad(format!("stage diagnostic severity {s}")),
        };
        let primary = r.span(source_len)?;
        let message = r.str()?;
        let fixes = r.u32()? as usize;
        let mut list = Vec::with_capacity(fixes.min(r.left() / 9));
        for _ in 0..fixes {
            let message = r.str()?;
            let safety = match r.u8()? {
                0 => FixSafety::Exact,
                1 => FixSafety::Suggestion,
                s => return bad(format!("stage fix safety {s}")),
            };
            let edits = r.u32()? as usize;
            let mut e = Vec::with_capacity(edits.min(r.left() / 12));
            for _ in 0..edits {
                let span = r.span(source_len)?;
                e.push((span, r.str()?));
            }
            list.push(DiagnosticFix {
                message,
                safety,
                edits: e,
            });
        }
        out.push(Diagnostic {
            code,
            severity,
            primary,
            message,
            fixes: list,
        });
    }
    if r.left() != 0 {
        return bad("bytes after a stage's diagnostic records");
    }
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, n: usize) -> Result<&[u8], ColumnError> {
        let Some(b) = self.bytes.get(self.at..self.at + n) else {
            return bad("a stage diagnostic record past its section's end");
        };
        self.at += n;
        Ok(b)
    }

    fn u8(&mut self) -> Result<u8, ColumnError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, ColumnError> {
        self.take(4).map(le32)
    }

    fn str(&mut self) -> Result<String, ColumnError> {
        let n = self.u32()? as usize;
        match core::str::from_utf8(self.take(n)?) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => bad("a stage diagnostic string that is not UTF-8"),
        }
    }

    fn span(&mut self, source_len: u32) -> Result<Span, ColumnError> {
        let (lo, hi) = (self.u32()?, self.u32()?);
        if lo > hi || hi > source_len {
            return bad(format!(
                "a stage diagnostic span {lo}..{hi} outside the source"
            ));
        }
        Ok(Span {
            file: FileId::from_raw(0),
            lo,
            hi,
        })
    }
}

/// Every column of `parse`, and `lexed_diagnostics`, the lexer's: what a
/// stage gives with `skeleton`, for tests and measurements.
#[must_use]
pub fn export(
    lexed_diagnostics: &[Diagnostic],
    parse: &Parse,
    skeleton: &HeaderSkeleton,
) -> Vec<(Tag, Owned)> {
    let mut out = export_tokens(&parse.tokens, lexed_diagnostics);
    let (kind, first, last, len) = parse.tree.columns();
    let ids = |v: &[TokenIdx]| Owned::Words(v.iter().map(|t| t.raw()).collect());
    let nodes = |v: &[NodeIdx]| Owned::Words(v.iter().map(|n| n.raw()).collect());
    out.extend([
        (
            Tag::NodeKind,
            Owned::Halves(kind.iter().map(|k| *k as u16).collect()),
        ),
        (Tag::NodeFirst, ids(first)),
        (Tag::NodeLast, ids(last)),
        (Tag::NodeLen, Owned::Words(len.to_vec())),
        (
            Tag::ParseDiagnostics,
            Owned::Bytes(encode_diagnostics(&parse.diagnostics)),
        ),
        (Tag::Broken, nodes(&parse.broken)),
        (Tag::Whole, nodes(&parse.whole)),
        (Tag::Skeleton, Owned::Words(skeleton.column())),
    ]);
    out
}

fn export_tokens(t: &TokenBuf, diagnostics: &[Diagnostic]) -> Vec<(Tag, Owned)> {
    let words = |v: &[u32]| Owned::Words(v.to_vec());
    vec![
        (
            Tag::TokKind,
            Owned::Bytes(t.kind.iter().map(|k| *k as u8).collect()),
        ),
        (Tag::TokStart, words(&t.start)),
        (Tag::TokEnd, words(&t.end)),
        (Tag::LineFirst, words(&t.line_first)),
        (Tag::LineStart, words(&t.line_start)),
        (
            Tag::LineTok,
            Owned::Words(t.line_tok.iter().map(|i| i.raw()).collect()),
        ),
        (Tag::LineIndent, Owned::Halves(t.line_indent.clone())),
        (
            Tag::LineFlags,
            Owned::Bytes(t.line_flags.iter().map(|f| f.0).collect()),
        ),
        (Tag::ComStart, words(&t.com_start)),
        (Tag::ComEnd, words(&t.com_end)),
        (
            Tag::ComKind,
            Owned::Bytes(t.com_kind.iter().map(|k| *k as u8).collect()),
        ),
        (Tag::Resync, words(&t.resync)),
        (
            Tag::LexDiagnostics,
            Owned::Bytes(encode_diagnostics(diagnostics)),
        ),
    ]
}

/// One record list: count, then per diagnostic its code's name, severity,
/// span, message and fixes, every length a `u32` and every string UTF-8.
/// A code crosses by name, so a stage never depends on the numbering.
#[must_use]
pub fn encode_diagnostics(diagnostics: &[Diagnostic]) -> Vec<u8> {
    let mut out = Vec::new();
    let out = &mut out;
    let str = |out: &mut Vec<u8>, s: &str| {
        out.extend_from_slice(&to_u32(s.len()).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    };
    out.extend_from_slice(&to_u32(diagnostics.len()).to_le_bytes());
    for d in diagnostics {
        str(out, d.code.as_str());
        out.push(match d.severity {
            Severity::Error => 0,
            Severity::Warning => 1,
        });
        out.extend_from_slice(&d.primary.lo.to_le_bytes());
        out.extend_from_slice(&d.primary.hi.to_le_bytes());
        str(out, &d.message);
        out.extend_from_slice(&to_u32(d.fixes.len()).to_le_bytes());
        for fix in &d.fixes {
            str(out, &fix.message);
            out.push(match fix.safety {
                FixSafety::Exact => 0,
                FixSafety::Suggestion => 1,
            });
            out.extend_from_slice(&to_u32(fix.edits.len()).to_le_bytes());
            for (span, text) in &fix.edits {
                out.extend_from_slice(&span.lo.to_le_bytes());
                out.extend_from_slice(&span.hi.to_le_bytes());
                str(out, text);
            }
        }
    }
    std::mem::take(out)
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

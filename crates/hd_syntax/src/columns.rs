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
//! The stage gives the token columns and the lexer's diagnostics, which
//! the Rust parser then reads, or those and the tree columns, which make
//! the whole [`Parse`], or none, which declines the file to the Rust
//! stage.

use hd_base::{FileId, NodeIdx, Span, TokenIdx};
use hd_diag::{Code, Diagnostic, DiagnosticFix, FixSafety, Severity};

use crate::{CommentKind, GreenTree, Lexed, LineFlags, Parse, SyntaxKind, TokenBuf, TokenKind};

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
}

const TAGS: usize = Tag::Whole as usize + 1;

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

/// The token columns.
const TOKEN_TAGS: [Tag; 13] = [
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
];

/// The tree columns.
const TREE_TAGS: [Tag; 7] = [
    Tag::NodeKind,
    Tag::NodeFirst,
    Tag::NodeLast,
    Tag::NodeLen,
    Tag::ParseDiagnostics,
    Tag::Broken,
    Tag::Whole,
];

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

/// What the syntax stage gave back: the lexer's output, and the parser's
/// when the stage parsed too.
#[derive(Clone, Debug)]
pub struct Syntax {
    pub lexed: Lexed,
    tree: Option<Tree>,
}

#[derive(Clone, Debug)]
struct Tree {
    green: GreenTree,
    diagnostics: Vec<Diagnostic>,
    broken: Vec<NodeIdx>,
    whole: Vec<NodeIdx>,
}

impl Syntax {
    /// The Rust lexer's output alone, which the Rust parser completes.
    #[must_use]
    pub fn lexed(lexed: Lexed) -> Syntax {
        Syntax { lexed, tree: None }
    }

    /// Whether the stage parsed, so [`Self::into_parse`] runs no parser.
    #[must_use]
    pub fn has_tree(&self) -> bool {
        self.tree.is_some()
    }

    /// The parse of `source`, the text these columns describe: the
    /// stage's when it parsed, else the Rust parser's over its tokens.
    #[must_use]
    pub fn into_parse(self, source: &[u8]) -> Parse {
        match self.tree {
            Some(t) => {
                Parse::from_parts(self.lexed.tokens, t.green, t.diagnostics, t.broken, t.whole)
            }
            #[cfg(feature = "rust-syntax")]
            None => crate::parse_lexed(source, self.lexed),
            #[cfg(not(feature = "rust-syntax"))]
            None => Parse::failed(&format!(
                "the ported stage gave the tokens of {} bytes and no tree",
                source.len()
            )),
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
}

impl Columns {
    /// No column yet, for the stage's output on `source`.
    #[must_use]
    pub fn new(source: &[u8]) -> Columns {
        Columns {
            len: to_u32(source.len()),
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
        }
        Ok(())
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
        if let Some(tag) = TOKEN_TAGS.iter().find(|t| !self.put[**t as usize]) {
            return bad(format!("the stage gave no {tag:?} column"));
        }
        let tree_present = TREE_TAGS.iter().filter(|t| self.put[**t as usize]).count();
        if tree_present != 0 && tree_present != TREE_TAGS.len() {
            return bad("the stage gave some tree columns but not all");
        }
        self.check_tokens()?;
        let lexed = Lexed {
            tokens: self.tokens,
            diagnostics: self.lex_diagnostics,
        };
        if tree_present == 0 {
            return Ok(Some(Syntax { lexed, tree: None }));
        }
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
        let tree = Tree {
            green: GreenTree::from_columns(
                self.node_kind,
                self.node_first,
                self.node_last,
                self.node_len,
            ),
            diagnostics: self.parse_diagnostics,
            broken: self.broken,
            whole: self.whole,
        };
        Ok(Some(Syntax {
            lexed,
            tree: Some(tree),
        }))
    }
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
/// stage that lexed and parsed gives, for tests and measurements.
#[must_use]
pub fn export(lexed_diagnostics: &[Diagnostic], parse: &Parse) -> Vec<(Tag, Owned)> {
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
    ]);
    out
}

/// The token columns of `lexed`: what a stage that only lexed gives.
#[must_use]
pub fn export_lexed(lexed: &Lexed) -> Vec<(Tag, Owned)> {
    export_tokens(&lexed.tokens, &lexed.diagnostics)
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

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &[&str] = &[
        "",
        "fn main() -> void:\n    println(\"hi ${1 + 2:>4}\")\n",
        "## Module doc.\n\n# plain\nstruct P:\n    x: i32 # tail\n\n\tfn broken(:\n",
        "fn f(\nfn g() -> i32: 1\n'unterminated \"string\n",
    ];

    fn columns_of(text: &str) -> Vec<(Tag, Owned)> {
        let lexed = crate::lex(text.as_bytes());
        let diagnostics = lexed.diagnostics.clone();
        let parse = crate::parse_lexed(text.as_bytes(), lexed);
        export(&diagnostics, &parse)
    }

    fn take(text: &str, columns: &[(Tag, Owned)]) -> Result<Option<Syntax>, ColumnError> {
        let mut c = Columns::new(text.as_bytes());
        for (tag, values) in columns {
            c.put(*tag, values.column())?;
        }
        c.finish()
    }

    #[test]
    fn a_parse_round_trips_column_for_column() {
        let corpus = include_str!("parser/mod.rs");
        for text in SOURCES.iter().copied().chain([corpus]) {
            let columns = columns_of(text);
            let syntax = take(text, &columns).unwrap().unwrap();
            assert!(syntax.has_tree());
            let lexed_diagnostics = syntax.lexed.diagnostics.clone();
            let parse = syntax.into_parse(text.as_bytes());
            assert_eq!(export(&lexed_diagnostics, &parse), columns);
            let rust = crate::parse(text.as_bytes());
            assert_eq!(parse.items, rust.items);
            assert_eq!(parse.diagnostics, rust.diagnostics);
        }
    }

    #[test]
    fn token_columns_are_parsed_by_the_rust_parser() {
        for text in SOURCES {
            let lexed = crate::lex(text.as_bytes());
            let columns = export_lexed(&lexed);
            let syntax = take(text, &columns).unwrap().unwrap();
            assert!(!syntax.has_tree());
            assert_eq!(export_lexed(&syntax.lexed), columns);
            let parse = syntax.into_parse(text.as_bytes());
            let rust = crate::parse(text.as_bytes());
            assert_eq!(parse.diagnostics, rust.diagnostics);
            assert_eq!(parse.tree.len(), rust.tree.len());
        }
    }

    /// One copy per column (#3389): each put copies its column once, so
    /// the columns count one copy each and their bytes once.
    #[test]
    fn taking_columns_copies_each_once() {
        let corpus = include_str!("parser/mod.rs");
        for text in [SOURCES[1], corpus] {
            let columns = columns_of(text);
            let payload: usize = columns
                .iter()
                .map(|(_, v)| v.column().len() * v.column().width())
                .sum();
            let (syntax, copies, bytes) =
                crate::work::count_column_copies(|| take(text, &columns).unwrap().unwrap());
            assert!(syntax.has_tree());
            assert_eq!(copies, (TOKEN_TAGS.len() + TREE_TAGS.len()) as u64);
            assert_eq!(bytes, payload as u64);
        }
    }

    #[test]
    fn bad_columns_are_refused_with_their_reason() {
        let text = SOURCES[1];
        let good = columns_of(text);
        let refuse = |columns: &[(Tag, Owned)], why: &str| {
            let error = take(text, columns).unwrap_err();
            assert!(error.0.contains(why), "{error} lacks {why}");
        };
        let with = |tag: Tag, values: Owned| {
            let mut c = good.clone();
            c.iter_mut().find(|(t, _)| *t == tag).unwrap().1 = values;
            c
        };
        refuse(
            &with(Tag::TokKind, Owned::Bytes(vec![250])),
            "TokKind element 0 out of range",
        );
        refuse(
            &with(Tag::TokStart, Owned::Bytes(vec![0])),
            "of 1-byte elements",
        );
        // A subtree past the tree's end.
        let Owned::Words(mut lens) = good
            .iter()
            .find(|(t, _)| *t == Tag::NodeLen)
            .unwrap()
            .1
            .clone()
        else {
            unreachable!("ruled out: NodeLen is a `u32` column");
        };
        lens[1] = u32::MAX;
        refuse(
            &with(Tag::NodeLen, Owned::Words(lens)),
            "NodeLen element 1 out of range",
        );
        refuse(
            &with(Tag::TokEnd, Owned::Words(vec![0])),
            "different lengths",
        );
        refuse(&good[..3], "no LineFirst column");
        let twice: Vec<_> = good.iter().chain(&good[..1]).cloned().collect();
        refuse(&twice, "TokKind twice");
        let offset = u32::try_from(text.len() + 1).unwrap();
        refuse(
            &with(Tag::TokStart, Owned::Words(vec![offset; 1])),
            "out of range",
        );
    }

    #[test]
    fn no_column_declines() {
        assert!(take("abc", &[]).unwrap().is_none());
    }

    #[test]
    fn tags_are_numbered_from_one() {
        assert_eq!(Tag::of(1), Some(Tag::TokKind));
        assert_eq!(Tag::of(20), Some(Tag::Whole));
        assert_eq!(Tag::of(0), None);
        assert_eq!(Tag::of(21), None);
    }
}

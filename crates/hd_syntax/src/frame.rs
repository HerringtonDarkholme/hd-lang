//! The stage frame (#3389): what the syntax stage takes and returns when
//! it runs outside this crate, as a ported hd stage under Wasmtime does
//! (`hd_driver::selfhost`). It is the Rust stage's own columns, flat and
//! little-endian, so building [`TokenBuf`] and [`GreenTree`] from a frame
//! is one copy per column, validated in the same pass, and no decoding
//! per token or node. The layout is in `crates/hd_syntax/DESIGN.md`
//! §4.7.
//!
//! ```text
//! header   magic "hdsf", version u32, section count u32, source length u32
//! table    per section: tag u32, payload bytes u32
//! payloads in table order, each at an 8-byte aligned offset
//! ```
//!
//! An input frame holds [`Tag::Source`]. An output frame holds the token
//! columns and the lexer's diagnostics, which the Rust parser then reads,
//! or those and the tree columns, which make the whole [`Parse`].

use hd_base::{FileId, NodeIdx, Span, TokenIdx};
use hd_diag::{Code, Diagnostic, DiagnosticFix, FixSafety, Severity};

use crate::{CommentKind, GreenTree, Lexed, LineFlags, Parse, SyntaxKind, TokenBuf, TokenKind};

pub const MAGIC: [u8; 4] = *b"hdsf";
pub const VERSION: u32 = 1;

/// A section's tag, its table entry's first word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Tag {
    /// The source bytes (input).
    Source = 1,
    /// `TokenBuf::kind`, one byte per token.
    TokKind,
    TokStart,
    TokEnd,
    LineFirst,
    LineStart,
    LineTok,
    /// `TokenBuf::line_indent`, two bytes per line.
    LineIndent,
    /// `TokenBuf::line_flags`, one byte per line.
    LineFlags,
    ComStart,
    ComEnd,
    /// `TokenBuf::com_kind`, one byte per comment.
    ComKind,
    Resync,
    /// The lexer's diagnostics, one record list (`Lexed::diagnostics`).
    LexDiagnostics,
    /// `GreenTree::kind`, two bytes per node.
    NodeKind,
    NodeFirst,
    NodeLast,
    NodeLen,
    /// The parse's diagnostics, lexer's included (`Parse::diagnostics`).
    ParseDiagnostics,
    Broken,
    Whole,
}

const TAGS: usize = Tag::Whole as usize + 1;

const ALL_TAGS: [Tag; TAGS - 1] = [
    Tag::Source,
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

/// The token columns, in the order a frame holds them.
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

/// The tree columns, in the order a frame holds them.
const TREE_TAGS: [Tag; 7] = [
    Tag::NodeKind,
    Tag::NodeFirst,
    Tag::NodeLast,
    Tag::NodeLen,
    Tag::ParseDiagnostics,
    Tag::Broken,
    Tag::Whole,
];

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
            None => crate::parse_lexed(source, self.lexed),
        }
    }
}

/// A frame that does not decode: a stage bug, never a user error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameError(pub String);

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn bad<T>(message: impl Into<String>) -> Result<T, FrameError> {
    Err(FrameError(message.into()))
}

// ---------------------------------------------------------------- writing

/// A frame being written: sections are appended in order, then
/// [`Self::finish`] writes the table. cost: one pass over each payload.
struct Writer {
    source_len: u32,
    table: Vec<(Tag, u32)>,
    payload: Vec<u8>,
}

impl Writer {
    fn new(source_len: usize, capacity: usize) -> Writer {
        Writer {
            source_len: to_u32(source_len),
            table: Vec::with_capacity(TAGS),
            payload: Vec::with_capacity(capacity),
        }
    }

    fn section(&mut self, tag: Tag, write: impl FnOnce(&mut Vec<u8>)) {
        let at = self.payload.len();
        write(&mut self.payload);
        self.table.push((tag, to_u32(self.payload.len() - at)));
        self.payload
            .resize(self.payload.len().next_multiple_of(8), 0);
    }

    fn u32s(&mut self, tag: Tag, values: impl Iterator<Item = u32>) {
        self.section(tag, |out| {
            for v in values {
                out.extend_from_slice(&v.to_le_bytes());
            }
        });
    }

    fn finish(self) -> Vec<u8> {
        let head = (16 + 8 * self.table.len()).next_multiple_of(8);
        let mut out = Vec::with_capacity(head + self.payload.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&to_u32(self.table.len()).to_le_bytes());
        out.extend_from_slice(&self.source_len.to_le_bytes());
        for (tag, len) in &self.table {
            out.extend_from_slice(&(*tag as u32).to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
        out.resize(head, 0);
        out.extend_from_slice(&self.payload);
        out
    }
}

/// The input frame of the syntax stage: `source`'s bytes.
#[must_use]
pub fn encode_source(source: &[u8]) -> Vec<u8> {
    let mut w = Writer::new(source.len(), source.len() + 8);
    w.section(Tag::Source, |out| out.extend_from_slice(source));
    w.finish()
}

/// The output frame of a stage that lexed `source_len` bytes into `lexed`.
#[must_use]
pub fn encode_lexed(source_len: usize, lexed: &Lexed) -> Vec<u8> {
    let mut w = Writer::new(source_len, token_bytes(&lexed.tokens));
    write_tokens(&mut w, lexed);
    w.finish()
}

/// The output frame of a stage that parsed `source_len` bytes: `lexed`,
/// the lexer's output, and `parse`, the parser's over it.
#[must_use]
pub fn encode_parse(source_len: usize, lexed_diagnostics: &[Diagnostic], parse: &Parse) -> Vec<u8> {
    let tokens = &parse.tokens;
    let mut w = Writer::new(source_len, token_bytes(tokens) + 14 * parse.tree.len());
    write_token_columns(&mut w, tokens);
    w.section(Tag::LexDiagnostics, |out| {
        write_diagnostics(out, lexed_diagnostics);
    });
    let (kind, first, last, len) = parse.tree.columns();
    w.section(Tag::NodeKind, |out| {
        for k in kind {
            out.extend_from_slice(&(*k as u16).to_le_bytes());
        }
    });
    w.u32s(Tag::NodeFirst, first.iter().map(|t| t.raw()));
    w.u32s(Tag::NodeLast, last.iter().map(|t| t.raw()));
    w.u32s(Tag::NodeLen, len.iter().copied());
    w.section(Tag::ParseDiagnostics, |out| {
        write_diagnostics(out, &parse.diagnostics);
    });
    w.u32s(Tag::Broken, parse.broken.iter().map(|n| n.raw()));
    w.u32s(Tag::Whole, parse.whole.iter().map(|n| n.raw()));
    w.finish()
}

fn token_bytes(t: &TokenBuf) -> usize {
    9 * t.kind.len() + 15 * t.line_start.len() + 9 * t.com_start.len() + 64 * TAGS
}

fn write_tokens(w: &mut Writer, lexed: &Lexed) {
    write_token_columns(w, &lexed.tokens);
    w.section(Tag::LexDiagnostics, |out| {
        write_diagnostics(out, &lexed.diagnostics);
    });
}

fn write_token_columns(w: &mut Writer, t: &TokenBuf) {
    w.section(Tag::TokKind, |out| {
        out.extend(t.kind.iter().map(|k| *k as u8));
    });
    w.u32s(Tag::TokStart, t.start.iter().copied());
    w.u32s(Tag::TokEnd, t.end.iter().copied());
    w.u32s(Tag::LineFirst, t.line_first.iter().copied());
    w.u32s(Tag::LineStart, t.line_start.iter().copied());
    w.u32s(Tag::LineTok, t.line_tok.iter().map(|t| t.raw()));
    w.section(Tag::LineIndent, |out| {
        for v in &t.line_indent {
            out.extend_from_slice(&v.to_le_bytes());
        }
    });
    w.section(Tag::LineFlags, |out| {
        out.extend(t.line_flags.iter().map(|f| f.0));
    });
    w.u32s(Tag::ComStart, t.com_start.iter().copied());
    w.u32s(Tag::ComEnd, t.com_end.iter().copied());
    w.section(Tag::ComKind, |out| {
        out.extend(t.com_kind.iter().map(|k| *k as u8));
    });
    w.u32s(Tag::Resync, t.resync.iter().copied());
}

/// One record list: count, then per diagnostic its code's name, severity,
/// span, message and fixes, every length a `u32` and every string UTF-8.
/// A code crosses by name, so a stage never depends on the numbering.
fn write_diagnostics(out: &mut Vec<u8>, diagnostics: &[Diagnostic]) {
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
}

// ---------------------------------------------------------------- reading

/// A frame's sections, by tag. cost: O(sections).
pub struct Frame<'a> {
    pub source_len: u32,
    sections: [Option<&'a [u8]>; TAGS],
}

impl<'a> Frame<'a> {
    /// Reads the header and table of `bytes`, checking every offset.
    pub fn read(bytes: &'a [u8]) -> Result<Frame<'a>, FrameError> {
        let word = |at: usize| {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        if bytes.get(..4) != Some(&MAGIC[..]) {
            return bad("not a stage frame (no `hdsf` magic)");
        }
        let (Some(version), Some(count), Some(source_len)) = (word(4), word(8), word(12)) else {
            return bad("a stage frame shorter than its header");
        };
        if version != VERSION {
            return bad(format!("stage frame version {version}, expected {VERSION}"));
        }
        let count = count as usize;
        if count >= TAGS {
            return bad(format!("a stage frame of {count} sections"));
        }
        let mut sections = [None; TAGS];
        let mut at = (16 + 8 * count).next_multiple_of(8);
        for i in 0..count {
            let (Some(tag), Some(len)) = (word(16 + 8 * i), word(20 + 8 * i)) else {
                return bad("a stage frame shorter than its table");
            };
            let Some(slot) = sections.get_mut(tag as usize).filter(|_| tag != 0) else {
                return bad(format!("unknown stage frame section {tag}"));
            };
            if slot.is_some() {
                return bad(format!("stage frame section {tag} twice"));
            }
            let end = at + len as usize;
            let Some(payload) = bytes.get(at..end) else {
                return bad(format!("stage frame section {tag} past the frame's end"));
            };
            *slot = Some(payload);
            at = end.next_multiple_of(8);
        }
        Ok(Frame {
            source_len,
            sections,
        })
    }

    #[must_use]
    pub fn get(&self, tag: Tag) -> Option<&'a [u8]> {
        self.sections[tag as usize]
    }

    fn need(&self, tag: Tag) -> Result<&'a [u8], FrameError> {
        self.get(tag)
            .map_or_else(|| bad(format!("stage frame has no {tag:?} section")), Ok)
    }

    /// The source of an input frame.
    pub fn source(&self) -> Result<&'a [u8], FrameError> {
        let s = self.need(Tag::Source)?;
        if s.len() != self.source_len as usize {
            return bad("stage frame source length differs from its header");
        }
        Ok(s)
    }
}

/// Decodes a syntax stage's output frame for `source`, the text it was
/// given; `None` when the frame holds no section, which hands the file
/// to the Rust stage (a stage ported in parts declines what it does not
/// build yet). cost: one copy per column, each validated as it is
/// copied: O(frame bytes) in all, and no work per token beyond that copy.
pub fn decode(bytes: &[u8], source: &[u8]) -> Result<Option<Syntax>, FrameError> {
    let frame = Frame::read(bytes)?;
    if frame.source_len as usize != source.len() {
        return bad(format!(
            "the stage's columns describe {} source bytes; the file has {}",
            frame.source_len,
            source.len()
        ));
    }
    if frame.sections.iter().all(Option::is_none) {
        return Ok(None);
    }
    let len = frame.source_len;
    let tree_present = TREE_TAGS
        .iter()
        .filter(|t| frame.get(**t).is_some())
        .count();
    for tag in TOKEN_TAGS {
        frame.need(tag)?;
    }
    if tree_present != 0 && tree_present != TREE_TAGS.len() {
        return bad("stage frame has some tree columns but not all");
    }
    let kind = column(frame.need(Tag::TokKind)?, 1, |b| {
        TOKEN_KINDS.get(usize::from(b[0])).copied()
    })?;
    let n = kind.len();
    let offset = |b: &[u8]| Some(le32(b)).filter(|v| *v <= len);
    let start = column(frame.need(Tag::TokStart)?, 4, offset)?;
    let end = column(frame.need(Tag::TokEnd)?, 4, offset)?;
    let line_first = column(frame.need(Tag::LineFirst)?, 4, |b| Some(le32(b)))?;
    let line_start = column(frame.need(Tag::LineStart)?, 4, offset)?;
    let line_tok = column(frame.need(Tag::LineTok)?, 4, |b| {
        token_or_none(le32(b), n).map(TokenIdx::from_raw)
    })?;
    let line_indent = column(frame.need(Tag::LineIndent)?, 2, |b| {
        Some(u16::from_le_bytes([b[0], b[1]]))
    })?;
    let line_flags = column(frame.need(Tag::LineFlags)?, 1, |b| Some(LineFlags(b[0])))?;
    let com_start = column(frame.need(Tag::ComStart)?, 4, offset)?;
    let com_end = column(frame.need(Tag::ComEnd)?, 4, offset)?;
    let com_kind = column(frame.need(Tag::ComKind)?, 1, |b| match b[0] {
        0 => Some(CommentKind::Plain),
        1 => Some(CommentKind::Doc),
        2 => Some(CommentKind::ModuleDoc),
        _ => None,
    })?;
    let resync = column(frame.need(Tag::Resync)?, 4, |b| {
        Some(le32(b)).filter(|t| (*t as usize) < n.max(1))
    })?;
    if start.len() != n || end.len() != n {
        return bad("stage token columns of different lengths");
    }
    let lines = line_start.len();
    if line_tok.len() != lines || line_indent.len() != lines || line_flags.len() != lines {
        return bad("stage line columns of different lengths");
    }
    if line_first.len() > n.div_ceil(32) {
        return bad("stage line_first bitset longer than the tokens");
    }
    if com_end.len() != com_start.len() || com_kind.len() != com_start.len() {
        return bad("stage comment columns of different lengths");
    }
    let lexed = Lexed {
        tokens: TokenBuf {
            kind,
            start,
            end,
            symbols: Vec::new(),
            line_first,
            line_start,
            line_tok,
            line_indent,
            line_flags,
            com_start,
            com_end,
            com_kind,
            resync,
        },
        diagnostics: diagnostics(frame.need(Tag::LexDiagnostics)?, len)?,
    };
    if tree_present == 0 {
        return Ok(Some(Syntax { lexed, tree: None }));
    }
    let node_kind = column(frame.need(Tag::NodeKind)?, 2, |b| {
        SYNTAX_KINDS
            .get(usize::from(u16::from_le_bytes([b[0], b[1]])))
            .copied()
    })?;
    let nodes = node_kind.len();
    let token = |b: &[u8]| token_or_none(le32(b), n).map(TokenIdx::from_raw);
    let first = column(frame.need(Tag::NodeFirst)?, 4, token)?;
    let last = column(frame.need(Tag::NodeLast)?, 4, token)?;
    // A subtree's length counts the node and stays inside the tree; with
    // each node at an index below `nodes`, every walk stays in bounds.
    let mut at = 0u32;
    let subtree_len = column(frame.need(Tag::NodeLen)?, 4, |b| {
        let v = le32(b);
        let ok = v >= 1 && (at as usize) + (v as usize) <= nodes;
        at += 1;
        ok.then_some(v)
    })?;
    if first.len() != nodes || last.len() != nodes || subtree_len.len() != nodes {
        return bad("stage tree columns of different lengths");
    }
    if nodes == 0 || node_kind[0] != SyntaxKind::Root || subtree_len[0] as usize != nodes {
        return bad("stage tree has no root spanning every node");
    }
    let node = |b: &[u8]| {
        Some(le32(b))
            .filter(|v| (*v as usize) < nodes)
            .map(NodeIdx::from_raw)
    };
    let broken = column(frame.need(Tag::Broken)?, 4, node)?;
    let whole = column(frame.need(Tag::Whole)?, 4, node)?;
    let tree = Tree {
        green: GreenTree::from_columns(node_kind, first, last, subtree_len),
        diagnostics: diagnostics(frame.need(Tag::ParseDiagnostics)?, len)?,
        broken,
        whole,
    };
    Ok(Some(Syntax {
        lexed,
        tree: Some(tree),
    }))
}

/// The output frame of a stage that declines `source_len` bytes: no
/// section, so the Rust stage builds every column ([`decode`]).
#[must_use]
pub fn encode_declined(source_len: usize) -> Vec<u8> {
    Writer::new(source_len, 0).finish()
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// A token index below `n`, or the `NONE` sentinel (`u32::MAX`).
fn token_or_none(v: u32, n: usize) -> Option<u32> {
    ((v as usize) < n || v == u32::MAX).then_some(v)
}

/// One column copy: `bytes`, `width` bytes per element, each converted
/// and checked by `item` as it is copied. cost: O(bytes), one copy.
fn column<T>(
    bytes: &[u8],
    width: usize,
    mut item: impl FnMut(&[u8]) -> Option<T>,
) -> Result<Vec<T>, FrameError> {
    if !bytes.len().is_multiple_of(width) {
        return bad("a stage column whose length is not a whole number of elements");
    }
    crate::work::frame_column(bytes.len());
    let mut out = Vec::with_capacity(bytes.len() / width);
    for (i, b) in bytes.chunks_exact(width).enumerate() {
        let Some(v) = item(b) else {
            return bad(format!("stage column element {i} out of range"));
        };
        out.push(v);
    }
    Ok(out)
}

/// A record list ([`write_diagnostics`]), each span inside the source.
fn diagnostics(bytes: &[u8], source_len: u32) -> Result<Vec<Diagnostic>, FrameError> {
    crate::work::frame_column(bytes.len());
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

    fn take(&mut self, n: usize) -> Result<&[u8], FrameError> {
        let Some(b) = self.bytes.get(self.at..self.at + n) else {
            return bad("a stage diagnostic record past its section's end");
        };
        self.at += n;
        Ok(b)
    }

    fn u8(&mut self) -> Result<u8, FrameError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, FrameError> {
        self.take(4).map(le32)
    }

    fn str(&mut self) -> Result<String, FrameError> {
        let n = self.u32()? as usize;
        match core::str::from_utf8(self.take(n)?) {
            Ok(s) => Ok(s.to_owned()),
            Err(_) => bad("a stage diagnostic string that is not UTF-8"),
        }
    }

    fn span(&mut self, source_len: u32) -> Result<Span, FrameError> {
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

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

// ------------------------------------------------------- the kind tables

/// Every [`TokenKind`], at its discriminant, so a frame's byte converts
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

    fn frame_of(text: &str) -> Vec<u8> {
        let lexed = crate::lex(text.as_bytes());
        let diagnostics = lexed.diagnostics.clone();
        let parse = crate::parse_lexed(text.as_bytes(), lexed);
        encode_parse(text.len(), &diagnostics, &parse)
    }

    #[test]
    fn a_parse_round_trips_byte_for_byte() {
        let corpus = include_str!("parser/mod.rs");
        for text in SOURCES.iter().copied().chain([corpus]) {
            let frame = frame_of(text);
            let syntax = decode(&frame, text.as_bytes()).unwrap().unwrap();
            assert!(syntax.has_tree());
            let lexed_diagnostics = syntax.lexed.diagnostics.clone();
            let parse = syntax.into_parse(text.as_bytes());
            assert_eq!(encode_parse(text.len(), &lexed_diagnostics, &parse), frame);
            let rust = crate::parse(text.as_bytes());
            assert_eq!(parse.items, rust.items);
            assert_eq!(parse.diagnostics, rust.diagnostics);
        }
    }

    #[test]
    fn a_token_frame_is_parsed_by_the_rust_parser() {
        for text in SOURCES {
            let lexed = crate::lex(text.as_bytes());
            let frame = encode_lexed(text.len(), &lexed);
            let syntax = decode(&frame, text.as_bytes()).unwrap().unwrap();
            assert!(!syntax.has_tree());
            assert_eq!(encode_lexed(text.len(), &syntax.lexed), frame);
            let parse = syntax.into_parse(text.as_bytes());
            let rust = crate::parse(text.as_bytes());
            assert_eq!(parse.diagnostics, rust.diagnostics);
            assert_eq!(parse.tree.len(), rust.tree.len());
        }
    }

    /// One copy per column (#3389): the decoder copies each section once,
    /// so it counts one copy per section and the payload bytes once.
    #[test]
    fn decoding_copies_each_column_once() {
        let corpus = include_str!("parser/mod.rs");
        for text in [SOURCES[1], corpus] {
            let frame = frame_of(text);
            let read = Frame::read(&frame).unwrap();
            let sections: Vec<&[u8]> = ALL_TAGS.iter().filter_map(|t| read.get(*t)).collect();
            let payload: usize = sections.iter().map(|s| s.len()).sum();
            let (syntax, columns, bytes) = crate::work::count_frame_copies(|| {
                decode(&frame, text.as_bytes()).unwrap().unwrap()
            });
            assert!(syntax.has_tree());
            assert_eq!(columns, sections.len() as u64);
            assert_eq!(columns, (TOKEN_TAGS.len() + TREE_TAGS.len()) as u64);
            assert_eq!(bytes, payload as u64);
        }
    }

    #[test]
    fn a_bad_frame_is_refused_with_its_reason() {
        let text = SOURCES[1];
        let good = frame_of(text);
        let refuse = |frame: &[u8], source: &[u8], why: &str| {
            let error = decode(frame, source).unwrap_err();
            assert!(error.0.contains(why), "{error} lacks {why}");
        };
        refuse(b"nope", text.as_bytes(), "magic");
        refuse(&good, b"short", "describe");
        // The first token's kind past the table.
        let read = Frame::read(&good).unwrap();
        let kinds = read.get(Tag::TokKind).unwrap();
        let at = kinds.as_ptr() as usize - good.as_ptr() as usize;
        let mut bad_kind = good.clone();
        bad_kind[at] = 250;
        refuse(&bad_kind, text.as_bytes(), "out of range");
        // A subtree past the tree's end.
        let lens = read.get(Tag::NodeLen).unwrap();
        let at = lens.as_ptr() as usize - good.as_ptr() as usize;
        let mut bad_len = good.clone();
        bad_len[at + 4..at + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        refuse(&bad_len, text.as_bytes(), "out of range");
        // A section the table says runs past the frame.
        let mut cut = good.clone();
        cut.truncate(good.len() - 9);
        refuse(&cut, text.as_bytes(), "past the frame's end");
    }

    #[test]
    fn a_frame_with_no_section_declines() {
        assert!(decode(&encode_declined(3), b"abc").unwrap().is_none());
        assert!(decode(&encode_declined(2), b"abc").is_err());
    }

    #[test]
    fn an_input_frame_holds_the_source() {
        let frame = encode_source(b"fn main() -> void: pass\n");
        let read = Frame::read(&frame).unwrap();
        assert_eq!(read.source().unwrap(), b"fn main() -> void: pass\n");
    }
}

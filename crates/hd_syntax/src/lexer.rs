use crate::is_nfc;
use hd_base::{FileId, Span, Symbol, TokenIdx};
use hd_diag::{Code, Diagnostic, DiagnosticFix, FixSafety};
use unicode_ident::{is_xid_continue, is_xid_start};

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TokenKind {
    Error,
    Ident,
    RawIdent,
    Placeholder,
    Number,
    String,
    Char,
    /// `'name`: a lifetime variable (`lex.lifetime.form`).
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
    /// An interpolated string up to and including its first `${`.
    StrHead,
    /// From an interpolation's `}` up to and including the next `${`.
    StrMid,
    /// From the last interpolation's `}` through the closing quote.
    StrTail,
    /// A format spec, from its `:` up to the interpolation's `}`
    /// (`lex.interp.spec`), scanned raw.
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
}

const _: () = assert!(core::mem::size_of::<TokenKind>() == 1);

impl TokenKind {
    #[must_use]
    pub fn is_keyword(self) -> bool {
        self as u8 >= Self::KwSelfType as u8
    }

    #[must_use]
    pub const fn is_open_delimiter(self) -> bool {
        matches!(self, Self::LParen | Self::LBracket | Self::LBrace)
    }

    #[must_use]
    pub const fn is_close_delimiter(self) -> bool {
        matches!(self, Self::RParen | Self::RBracket | Self::RBrace)
    }

    /// Opens a nesting level for layout: a bracket or an interpolation.
    #[must_use]
    pub const fn opens(self) -> bool {
        matches!(
            self,
            Self::LParen | Self::LBracket | Self::LBrace | Self::StrHead
        )
    }

    /// Closes a nesting level for layout.
    #[must_use]
    pub const fn closes(self) -> bool {
        matches!(
            self,
            Self::RParen | Self::RBracket | Self::RBrace | Self::StrTail
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CommentKind {
    Plain,
    Doc,
    ModuleDoc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct LineFlags(pub u8);

impl LineFlags {
    pub const NON_ASCII: u8 = 1;
    pub const HAS_TAB: u8 = 2;
    pub const CONTINUES_STRING: u8 = 4;
}

#[derive(Clone, Debug, Default)]
pub struct TokenBuf {
    pub kind: Vec<TokenKind>,
    pub start: Vec<u32>,
    pub end: Vec<u32>,
    /// Identifier symbols in the owning compiler run's interner. Empty
    /// for standalone lexing/parsing, before a run supplies its interner.
    pub symbols: Vec<Symbol>,
    pub line_first: Vec<u32>,
    pub line_start: Vec<u32>,
    pub line_tok: Vec<TokenIdx>,
    pub line_indent: Vec<u16>,
    pub line_flags: Vec<LineFlags>,
    pub com_start: Vec<u32>,
    pub com_end: Vec<u32>,
    pub com_kind: Vec<CommentKind>,
    /// Tokens, in order, where a column-0 item start ended the scope of
    /// brackets left unclosed before it (`grammar.recovery.unclosed`).
    pub resync: Vec<u32>,
}

impl TokenBuf {
    /// Populate identifier symbols before this file enters a compiler
    /// run. The parser's item-index interner is deliberately independent.
    pub fn intern_symbols(&mut self, source: &str, interner: &hd_intern::ShardedInterner) {
        let mut symbols = Vec::with_capacity(self.len());
        for (i, kind) in self.kind.iter().enumerate() {
            let symbol = if matches!(
                kind,
                TokenKind::Ident
                    | TokenKind::RawIdent
                    | TokenKind::KwSelfType
                    | TokenKind::KwSelfValue
                    | TokenKind::Lifetime
            ) {
                let text = self.text(TokenIdx::from_raw(to_u32(i)), source);
                let text = if *kind == TokenKind::RawIdent {
                    text.trim_matches('`')
                } else {
                    text
                };
                interner.intern(text)
            } else {
                Symbol::NONE
            };
            symbols.push(symbol);
        }
        self.symbols = symbols;
    }

    #[must_use]
    pub fn symbol(&self, token: TokenIdx) -> Option<Symbol> {
        let token = token.get()?;
        self.symbols
            .get(token.idx())
            .copied()
            .filter(|s| *s != Symbol::NONE)
    }

    /// The token at `index` ends unclosed brackets' scope: layout and
    /// parsing resume there at depth zero.
    #[must_use]
    pub fn is_resync(&self, index: usize) -> bool {
        !self.resync.is_empty() && self.resync.binary_search(&to_u32(index)).is_ok()
    }

    /// The token at `index` begins a column-0 line with a word that only a
    /// top-level item can start: `fn name`, `struct`, `enum`, `trait`,
    /// `impl`, `type`, `pub` or `tests`. No bracketed construct holds such
    /// a line, because a suite nested in brackets is indented deeper than
    /// the statement holding it.
    fn starts_item_at_column_zero(&self, index: usize) -> bool {
        let token = TokenIdx::from_raw(to_u32(index));
        if !self.is_line_first(token) || self.line_indent[self.line_of(self.start[index])] != 0 {
            return false;
        }
        match self.kind[index] {
            TokenKind::KwFn => matches!(
                self.kind.get(index + 1),
                Some(TokenKind::Ident | TokenKind::RawIdent)
            ),
            TokenKind::KwStruct
            | TokenKind::KwEnum
            | TokenKind::KwTrait
            | TokenKind::KwImpl
            | TokenKind::KwType
            | TokenKind::KwPub
            | TokenKind::KwTests => true,
            _ => false,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.kind.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kind.is_empty()
    }

    #[must_use]
    pub fn kind(&self, token: TokenIdx) -> TokenKind {
        self.kind[token.idx()]
    }

    #[must_use]
    pub fn span(&self, token: TokenIdx) -> (u32, u32) {
        (self.start[token.idx()], self.end[token.idx()])
    }

    #[must_use]
    pub fn text<'s>(&self, token: TokenIdx, source: &'s str) -> &'s str {
        let (start, end) = self.span(token);
        &source[start as usize..end as usize]
    }

    /// How a message names the token at `index`: its text in quotes
    /// (shortened when long), or the end of the file past the last token.
    pub(crate) fn describe(&self, index: usize, source: &str) -> String {
        if index >= self.len() {
            return "the end of the file".to_owned();
        }
        let text = &source[self.start[index] as usize..self.end[index] as usize];
        let first_line = text.lines().next().unwrap_or_default();
        let mut shown: String = first_line.chars().take(24).collect();
        if shown.len() < text.len() {
            shown.push_str("...");
        }
        format!("'{shown}'")
    }

    #[must_use]
    pub fn is_line_first(&self, token: TokenIdx) -> bool {
        let raw = token.raw() as usize;
        self.line_first
            .get(raw / 32)
            .is_some_and(|word| word & (1 << (raw % 32)) != 0)
    }

    /// The number of tokens of the module's lifecycle line
    /// (`grammar.annot.module-line`): the file's first line when it starts
    /// at column 0 with `@deprecated` or `@experimental`; 0 when the file
    /// has none.
    #[must_use]
    pub fn module_mark(&self, source: &str) -> usize {
        let word = |i: usize| &source[self.start[i] as usize..self.end[i] as usize];
        let marked = self.len() > 1
            && self.kind[0] == TokenKind::At
            && self.start[0] == 0
            && self.kind[1] == TokenKind::Ident
            && self.end[0] == self.start[1]
            && matches!(word(1), "deprecated" | "experimental");
        if !marked {
            return 0;
        }
        let second_line = self.line_start.get(1).copied().unwrap_or(u32::MAX);
        self.start.partition_point(|&start| start < second_line)
    }

    #[must_use]
    pub fn line_of(&self, offset: u32) -> usize {
        self.line_start
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    pub(crate) fn line_token_ends(&self) -> Vec<usize> {
        let mut ends = vec![self.len(); self.line_tok.len()];
        let mut next = self.len();
        for line in (0..self.line_tok.len()).rev() {
            ends[line] = next;
            if let Some(first) = self.line_tok[line].get() {
                next = first.idx();
            }
        }
        ends
    }

    #[must_use]
    pub fn reconstruct(&self, source: &str) -> String {
        let mut output = String::with_capacity(source.len());
        let mut previous = 0;
        for (&start, &end) in self.start.iter().zip(&self.end) {
            let start = start as usize;
            let end = end as usize;
            output.push_str(&source[previous..start]);
            output.push_str(&source[start..end]);
            previous = end;
        }
        output.push_str(&source[previous..]);
        output
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize, line: usize) {
        let token = self.kind.len();
        self.kind.push(kind);
        self.start.push(to_u32(start));
        self.end.push(to_u32(end));
        while self.line_first.len() <= token / 32 {
            self.line_first.push(0);
        }
        if self.line_tok[line].get().is_none()
            && self.line_flags[line].0 & LineFlags::CONTINUES_STRING == 0
        {
            self.line_tok[line] = TokenIdx::from_raw(to_u32(token));
            self.line_first[token / 32] |= 1 << (token % 32);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Lexed {
    pub tokens: TokenBuf,
    pub diagnostics: Vec<Diagnostic>,
}

/// `lex.limit.file-size.error`: a source file over
/// `hd_base::limits::FILE_SIZE` bytes.
const FILE_TOO_LARGE: &str =
    "this file is larger than the compiler allows (16 MiB); split it into modules";

#[must_use]
pub fn lex(source: &[u8]) -> Lexed {
    crate::work::lexed_bytes(source.len());
    if source.len() > hd_base::limits::FILE_SIZE as usize {
        return Lexed {
            diagnostics: vec![diagnostic(Code::FileTooLarge, 0, 0, FILE_TOO_LARGE)],
            ..Lexed::default()
        };
    }
    let Ok(text) = core::str::from_utf8(source) else {
        return Lexed {
            diagnostics: vec![diagnostic(
                Code::InvalidToken,
                0,
                source.len(),
                "source text is not valid UTF-8",
            )],
            ..Lexed::default()
        };
    };
    let mut lexer = Lexer::new(text);
    lexer.run();
    lexer.match_delimiters();
    lexer.module_doc();
    Lexed {
        tokens: lexer.tokens,
        diagnostics: lexer.diagnostics,
    }
}

struct Lexer<'s> {
    source: &'s str,
    bytes: &'s [u8],
    pos: usize,
    line: usize,
    tokens: TokenBuf,
    diagnostics: Vec<Diagnostic>,
    /// Open string frames: a newline inside one continues the string's line.
    string_depth: u32,
}

const TAB_IN_LITERAL: &str = "a tab inside a literal must be written as the '\\t' escape";

/// `grammar.limit.nesting.error`, for the lexer and the parser alike.
pub(crate) const NESTING_TOO_DEEP: &str = "source nests deeper than the implementation limit";

/// Interpolations nested deeper than this are text (`nesting-too-deep`).
const MAX_STRING_DEPTH: u32 = 64;

impl<'s> Lexer<'s> {
    fn new(source: &'s str) -> Self {
        let mut tokens = TokenBuf::default();
        let line_capacity = source.len() / 32 + 1;
        tokens.line_start.reserve(line_capacity);
        tokens.line_tok.reserve(line_capacity);
        tokens.line_indent.reserve(line_capacity);
        tokens.line_flags.reserve(line_capacity);
        build_lines(source.as_bytes(), &mut tokens);
        let token_capacity = source.len() / 4;
        tokens.kind.reserve(token_capacity);
        tokens.start.reserve(token_capacity);
        tokens.end.reserve(token_capacity);
        tokens.line_first.reserve(token_capacity / 32 + 1);
        tokens.com_start.reserve(line_capacity / 4 + 1);
        tokens.com_end.reserve(line_capacity / 4 + 1);
        tokens.com_kind.reserve(line_capacity / 4 + 1);
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            line: 0,
            tokens,
            diagnostics: Vec::new(),
            string_depth: 0,
        }
    }

    fn run(&mut self) {
        if self.bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            self.pos = 3;
        }
        while self.pos < self.bytes.len() {
            self.step();
        }
    }

    /// One token, comment, or run of trivia in code mode.
    fn step(&mut self) {
        match self.bytes[self.pos] {
            b' ' => self.pos += 1,
            b'\t' => {
                let message = if self.in_indentation() {
                    "indentation must contain spaces only"
                } else {
                    "tab characters are not permitted as whitespace"
                };
                self.error(Code::TabWhitespace, self.pos, self.pos + 1, message);
                self.pos += 1;
            }
            b'\n' => {
                self.pos += 1;
                self.new_line();
            }
            b'\r' if self.peek_byte(1) == Some(b'\n') => {
                self.pos += 2;
                self.new_line();
            }
            b'\r' => {
                self.error(
                    Code::InvalidToken,
                    self.pos,
                    self.pos + 1,
                    "a bare carriage return is not a line ending",
                );
                self.pos += 1;
                self.new_line();
            }
            b'#' => self.comment(),
            b'`' => self.raw_identifier(),
            b'"' => self.string(self.pos, false),
            b'\'' => self.lifetime_or_character(),
            b'0'..=b'9' => self.number(),
            byte if is_ident_start_byte(byte, self.source, self.pos) => self.identifier(),
            _ => self.punctuation_or_error(),
        }
    }

    /// Crosses a line ending; inside a string frame the new line continues it.
    fn new_line(&mut self) {
        self.line += 1;
        if self.string_depth > 0
            && let Some(flags) = self.tokens.line_flags.get_mut(self.line)
        {
            flags.0 |= LineFlags::CONTINUES_STRING;
        }
    }

    /// `lex.doc.module.v2`: the file's first documentation block, before any
    /// token but the module's lifecycle line and followed by a blank line,
    /// documents the module.
    fn module_doc(&mut self) {
        let mark = self.tokens.module_mark(self.source);
        let first_token = self.tokens.start.get(mark).map_or(u32::MAX, |&start| start);
        // A `##` after the lifecycle line, on its line, is commentary
        // (`lex.doc.trailing`).
        let after_mark = mark.checked_sub(1).map_or(0, |last| self.tokens.end[last]);
        let Some(begin) = (0..self.tokens.com_kind.len()).find(|&c| {
            self.tokens.com_kind[c] == CommentKind::Doc && self.tokens.com_start[c] >= after_mark
        }) else {
            return;
        };
        let mut end = begin;
        while end < self.tokens.com_kind.len()
            && self.tokens.com_kind[end] == CommentKind::Doc
            && self.tokens.com_start[end] < first_token
        {
            let line = self.tokens.line_of(self.tokens.com_start[end]);
            let adjacent =
                end == begin || self.tokens.line_of(self.tokens.com_start[end - 1]) + 1 == line;
            if !adjacent {
                break;
            }
            end += 1;
        }
        if end == begin {
            return;
        }
        let last_line = self.tokens.line_of(self.tokens.com_start[end - 1]);
        if last_line + 1 < self.tokens.line_start.len()
            && line_is_blank(self.bytes, last_line + 1, &self.tokens.line_start)
        {
            for kind in &mut self.tokens.com_kind[begin..end] {
                *kind = CommentKind::ModuleDoc;
            }
        }
    }

    /// `lex.delim.match`: each closer matches the most recent opener. A
    /// column-0 item start ends the scope of the openers still open before
    /// it (`grammar.recovery.unclosed`), so each reports `unclosed-delimiter`
    /// there and the next item is matched on its own.
    fn match_delimiters(&mut self) {
        let mut stack = Vec::<(TokenKind, usize)>::new();
        for index in 0..self.tokens.len() {
            let kind = self.tokens.kind[index];
            if !stack.is_empty() && self.tokens.starts_item_at_column_zero(index) {
                for (_, opener) in stack.drain(..) {
                    let (lo, hi) = (self.tokens.start[opener], self.tokens.end[opener]);
                    let text = &self.source[lo as usize..hi as usize];
                    let message = format!("unclosed '{text}' delimiter");
                    self.error(Code::UnclosedDelimiter, lo as usize, hi as usize, message);
                }
                self.tokens.resync.push(to_u32(index));
            }
            if kind.is_open_delimiter() {
                stack.push((kind, index));
            } else if kind.is_close_delimiter() {
                let matches = stack.last().is_some_and(|&(open, _)| {
                    matches!(
                        (open, kind),
                        (TokenKind::LParen, TokenKind::RParen)
                            | (TokenKind::LBracket, TokenKind::RBracket)
                            | (TokenKind::LBrace, TokenKind::RBrace)
                    )
                });
                if !matches {
                    let (lo, hi) = (self.tokens.start[index], self.tokens.end[index]);
                    let closer = &self.source[lo as usize..hi as usize];
                    let message = format!("unexpected '{closer}' delimiter");
                    self.error(Code::UnmatchedDelimiter, lo as usize, hi as usize, message);
                }
                // A wrong closer still closes the innermost opener, so one
                // mistake reports once.
                stack.pop();
            }
        }
        for (_, index) in stack {
            let (lo, hi) = (self.tokens.start[index], self.tokens.end[index]);
            let opener = &self.source[lo as usize..hi as usize];
            let message = format!("unclosed '{opener}' delimiter");
            self.error(Code::UnclosedDelimiter, lo as usize, hi as usize, message);
        }
    }

    fn comment(&mut self) {
        let start = self.pos;
        let doc = self.peek_byte(1) == Some(b'#');
        while self.pos < self.bytes.len() && !matches!(self.bytes[self.pos], b'\n' | b'\r') {
            self.pos += 1;
        }
        self.tokens.com_start.push(to_u32(start));
        self.tokens.com_end.push(to_u32(self.pos));
        self.tokens.com_kind.push(if doc {
            CommentKind::Doc
        } else {
            CommentKind::Plain
        });
    }

    fn raw_identifier(&mut self) {
        let start = self.pos;
        self.pos += 1;
        let content_start = self.pos;
        if !self.consume_identifier_chars() || self.peek_byte(0) != Some(b'`') {
            while self.pos < self.bytes.len()
                && !matches!(self.bytes[self.pos], b'`' | b'\n' | b'\r')
            {
                self.pos += char_len(self.source, self.pos);
            }
            if self.peek_byte(0) == Some(b'`') {
                self.pos += 1;
            }
            self.error(
                Code::InvalidToken,
                start,
                self.pos,
                "a backtick must enclose an identifier or reserved word",
            );
            self.tokens
                .push(TokenKind::Error, start, self.pos, self.line);
            return;
        }
        let content_end = self.pos;
        self.pos += 1;
        let content = &self.source[content_start..content_end];
        if content == "_" {
            self.error(
                Code::InvalidToken,
                start,
                self.pos,
                "a backtick must enclose an identifier or reserved word",
            );
        } else if !content.is_ascii() && !is_nfc(content) {
            let message = format!("identifier '{content}' is not NFC-normalized");
            self.error(Code::InvalidToken, start, self.pos, message);
        }
        self.tokens
            .push(TokenKind::RawIdent, start, self.pos, self.line);
    }

    fn identifier(&mut self) {
        let start = self.pos;
        self.consume_identifier_chars();
        let text = &self.source[start..self.pos];
        if self.peek_byte(0) == Some(b'"') {
            if keyword(text).is_none() {
                self.string(start, true);
                return;
            }
            // lex.literal-fn.reserved-glued: a reserved word in prefix position.
            let message = format!(
                "'{text}' is a reserved word, so it cannot prefix a string: write '{text} \"...'"
            );
            self.error(Code::SyntaxError, start, self.pos, message);
            self.fix_last("insert a space", self.pos, " ");
        }
        let kind = keyword(text).unwrap_or_else(|| {
            if text == "_" {
                TokenKind::Placeholder
            } else {
                TokenKind::Ident
            }
        });
        if !text.is_ascii() && !is_nfc(text) {
            let message = format!("identifier '{text}' is not NFC-normalized");
            self.error(Code::InvalidToken, start, self.pos, message);
        }
        self.tokens.push(kind, start, self.pos, self.line);
    }

    fn consume_identifier_chars(&mut self) -> bool {
        let start = self.pos;
        let Some(&first_byte) = self.bytes.get(self.pos) else {
            return false;
        };
        if first_byte.is_ascii() {
            if first_byte != b'_' && !first_byte.is_ascii_alphabetic() {
                return false;
            }
            self.pos += 1;
            while self
                .peek_byte(0)
                .is_some_and(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
            {
                self.pos += 1;
            }
            if self.peek_byte(0).is_none_or(|byte| byte.is_ascii()) {
                return true;
            }
        }
        let Some(first) = self.source[self.pos..].chars().next() else {
            return self.pos > start;
        };
        if self.pos == start && first != '_' && !is_xid_start(first) {
            return false;
        }
        if self.pos == start || is_xid_continue(first) {
            self.pos += first.len_utf8();
        } else {
            return true;
        }
        for ch in self.source[self.pos..].chars() {
            if ch == '_' || is_xid_continue(ch) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.pos > start
    }

    fn number(&mut self) {
        let start = self.pos;
        let mut radix = 10;
        if self.peek_byte(0) == Some(b'0') {
            radix = match self.peek_byte(1) {
                Some(b'b' | b'B') => 2,
                Some(b'o' | b'O') => 8,
                Some(b'x' | b'X') => 16,
                _ => 10,
            };
            if radix != 10 {
                self.pos += 2;
            }
        }
        let mut bad_separator = false;
        let mut previous_separator = false;
        while let Some(byte) = self.peek_byte(0) {
            if char::from(byte).is_digit(radix) {
                previous_separator = false;
                self.pos += 1;
            } else if byte == b'_' {
                bad_separator |= previous_separator;
                previous_separator = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        bad_separator |= previous_separator;
        if radix == 10 {
            if self.peek_byte(0) == Some(b'.')
                && self.peek_byte(1).is_some_and(|b| b.is_ascii_digit())
            {
                self.pos += 1;
                self.consume_decimal_digits(&mut bad_separator);
            }
            if matches!(self.peek_byte(0), Some(b'e' | b'E')) {
                let exponent = self.pos;
                let mut look = self.pos + 1;
                if self
                    .bytes
                    .get(look)
                    .is_some_and(|b| matches!(b, b'+' | b'-'))
                {
                    look += 1;
                }
                if self.bytes.get(look).is_some_and(u8::is_ascii_digit) {
                    self.pos = look;
                    self.consume_decimal_digits(&mut bad_separator);
                } else if self.bytes.get(look) == Some(&b'_') {
                    self.pos = look + 1;
                    while self
                        .peek_byte(0)
                        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    {
                        self.pos += 1;
                    }
                    bad_separator = true;
                } else {
                    self.pos = exponent;
                }
            }
            if self.source[self.pos..]
                .chars()
                .next()
                .is_some_and(is_xid_start)
            {
                let suffix = self.pos;
                self.consume_identifier_chars();
                if keyword(&self.source[suffix..self.pos]).is_some() {
                    // lex.literal-fn.reserved-glued: a reserved word as a suffix.
                    let number = &self.source[start..suffix];
                    let word = &self.source[suffix..self.pos];
                    let message = format!(
                        "'{word}' is a reserved word, so '{number}{word}' needs a space: write '{number} {word}'"
                    );
                    self.error(Code::SyntaxError, start, self.pos, message);
                    self.fix_last("insert a space", suffix, " ");
                }
            }
        } else if self.pos == start + 2 {
            let message = format!(
                "invalid integer literal '{}'",
                &self.source[start..self.pos]
            );
            self.error(Code::SyntaxError, start, self.pos, message);
        } else if self.source[self.pos..]
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_alphanumeric())
        {
            while self.source[self.pos..]
                .chars()
                .next()
                .is_some_and(|ch| ch == '_' || ch.is_alphanumeric())
            {
                self.pos += char_len(self.source, self.pos);
            }
            let literal = &self.source[start..self.pos];
            // Radix literals do not call suffix functions. A recognized
            // numeric suffix has an unambiguous conversion spelling.
            let target = [
                "i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64", "usize", "f32", "f64",
            ]
            .into_iter()
            .find(|target| literal.ends_with(target));
            if let Some(target) = target {
                let digits = literal[..literal.len() - target.len()].trim_end_matches('_');
                let mut d = diagnostic(
                    Code::SyntaxError,
                    start,
                    self.pos,
                    format!(
                        "a radix literal uses a conversion, not a suffix: write `{target}(value)` with any unary sign inside"
                    ),
                );
                // The lexer cannot distinguish a unary sign from a binary
                // operator. Leave signed cases to the hint rather than
                // move a sign across a checked conversion.
                if !matches!(
                    self.tokens.kind.last(),
                    Some(TokenKind::Plus | TokenKind::Minus)
                ) {
                    d.fixes.push(DiagnosticFix {
                        message: "convert the radix literal with a call".into(),
                        safety: FixSafety::Exact,
                        edits: vec![(d.primary, format!("{target}({digits})"))],
                    });
                }
                self.diagnostics.push(d);
            } else {
                let message = format!("invalid integer literal '{literal}'");
                self.error(Code::SyntaxError, start, self.pos, message);
            }
        }
        if bad_separator {
            let kind = if radix == 10 { "numeric" } else { "integer" };
            let message = format!("invalid {kind} literal '{}'", &self.source[start..self.pos]);
            self.error(Code::InvalidToken, start, self.pos, message);
        }
        self.tokens
            .push(TokenKind::Number, start, self.pos, self.line);
    }

    fn consume_decimal_digits(&mut self, bad: &mut bool) {
        let mut previous_separator = false;
        while let Some(byte) = self.peek_byte(0) {
            if byte.is_ascii_digit() {
                previous_separator = false;
                self.pos += 1;
            } else if byte == b'_' {
                *bad |= previous_separator;
                previous_separator = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        *bad |= previous_separator;
    }

    fn string(&mut self, start: usize, prefixed: bool) {
        debug_assert_eq!(self.peek_byte(0), Some(b'"'));
        let multiline = self.bytes.get(self.pos..self.pos.saturating_add(3)) == Some(b"\"\"\"");
        let delimiter = if multiline { 3 } else { 1 };
        self.pos += delimiter;
        self.string_depth += 1;
        let mut piece_start = start;
        let mut piece_line = self.line;
        let mut interpolated = false;
        let mut escaped = false;
        let mut closed = false;
        while self.pos < self.bytes.len() {
            if !escaped
                && self.bytes.get(self.pos..self.pos + delimiter) == Some(&b"\"\"\""[..delimiter])
            {
                self.pos += delimiter;
                closed = true;
                break;
            }
            let byte = self.bytes[self.pos];
            if !multiline && matches!(byte, b'\n' | b'\r') {
                break;
            }
            if byte == b'\t' {
                self.error(Code::TabWhitespace, self.pos, self.pos + 1, TAB_IN_LITERAL);
            }
            if byte == b'$' && !escaped {
                if self.peek_byte(1) == Some(b'{') && self.string_depth <= MAX_STRING_DEPTH {
                    let kind = if interpolated {
                        TokenKind::StrMid
                    } else {
                        TokenKind::StrHead
                    };
                    self.pos += 2;
                    self.tokens.push(kind, piece_start, self.pos, piece_line);
                    interpolated = true;
                    if !self.interpolation() {
                        // End of input inside the code: no tail piece.
                        self.string_depth -= 1;
                        self.error(
                            Code::UnterminatedString,
                            start,
                            self.pos,
                            "unterminated '${...}' interpolation",
                        );
                        return;
                    }
                    piece_start = self.pos;
                    piece_line = self.line;
                    self.pos += 1;
                    continue;
                }
                if self.peek_byte(1) == Some(b'{') {
                    self.error(
                        Code::NestingTooDeep,
                        self.pos,
                        self.pos + 2,
                        NESTING_TOO_DEEP,
                    );
                }
                self.dollar_name();
                continue;
            }
            if byte == b'\n' {
                self.pos += 1;
                self.new_line();
                escaped = false;
                continue;
            }
            if byte == b'\r' && self.peek_byte(1) == Some(b'\n') {
                self.pos += 2;
                self.new_line();
                escaped = false;
                continue;
            }
            if !prefixed && byte == b'\\' && !escaped {
                if !valid_escape(self.bytes, self.pos) {
                    self.invalid_escape();
                }
                escaped = true;
            } else {
                escaped = prefixed && byte == b'\\' && !escaped;
            }
            self.pos += 1;
        }
        self.string_depth -= 1;
        if !closed {
            self.error(
                Code::UnterminatedString,
                start,
                self.pos,
                "unterminated literal",
            );
        }
        let kind = if interpolated {
            TokenKind::StrTail
        } else if closed {
            TokenKind::String
        } else {
            TokenKind::Error
        };
        self.tokens.push(kind, piece_start, self.pos, piece_line);
    }

    /// `$name` in a string: a reserved word other than `self` is an error
    /// (`lex.interp.reserved-dollar`); any other `$` is text.
    fn dollar_name(&mut self) {
        let dollar = self.pos;
        self.pos += 1;
        let Some(byte) = self.peek_byte(0) else {
            return;
        };
        if !is_ident_start_byte(byte, self.source, self.pos) {
            return;
        }
        let name = self.pos;
        self.consume_identifier_chars();
        let text = &self.source[name..self.pos];
        if text != "self" && keyword(text).is_some() {
            self.error(
                Code::SyntaxError,
                dollar,
                self.pos,
                "an unescaped '$' must be followed by an identifier, 'self', or '{'",
            );
        }
    }

    /// Lexes code tokens inside `${...}` up to the matching `}`, which is
    /// left unconsumed. False at end of input. The first `:` token at
    /// bracket depth 0 starts a format spec (`lex.interp.spec`); `::` and
    /// `:=` are other tokens.
    fn interpolation(&mut self) -> bool {
        let mut braces = 0_u32;
        let mut brackets = 0_u32;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'{' => braces += 1,
                b'}' if braces == 0 => return true,
                b'}' => braces -= 1,
                b'(' | b'[' => brackets += 1,
                b')' | b']' => brackets = brackets.saturating_sub(1),
                b':' if braces == 0
                    && brackets == 0
                    && !matches!(self.peek_byte(1), Some(b':' | b'=')) =>
                {
                    return self.format_spec();
                }
                _ => {}
            }
            self.step();
        }
        false
    }

    /// The raw spec from its `:` to the `}`, left unconsumed. A spec
    /// never crosses a line: false at a line end or the end of input.
    fn format_spec(&mut self) -> bool {
        let start = self.pos;
        let end = self.bytes[start..]
            .iter()
            .position(|b| matches!(b, b'}' | b'\n' | b'\r'))
            .map_or(self.bytes.len(), |n| start + n);
        self.pos = end;
        self.tokens
            .push(TokenKind::FormatSpec, start, end, self.line);
        self.bytes.get(end) == Some(&b'}')
    }

    /// `lex.lifetime.form`: an apostrophe and an identifier with no closing
    /// `'` is a lifetime; anything else is a character literal.
    fn lifetime_or_character(&mut self) {
        let start = self.pos;
        self.pos += 1;
        if self.consume_identifier_chars() && self.peek_byte(0) != Some(b'\'') {
            self.tokens
                .push(TokenKind::Lifetime, start, self.pos, self.line);
            return;
        }
        self.pos = start;
        self.character();
    }

    fn character(&mut self) {
        let start = self.pos;
        self.pos += 1;
        let mut closed = false;
        let mut scalars = 0_u32;
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            if matches!(byte, b'\n' | b'\r') {
                break;
            }
            if byte == b'\t' {
                self.error(Code::TabWhitespace, self.pos, self.pos + 1, TAB_IN_LITERAL);
            }
            if byte == b'\'' {
                self.pos += 1;
                closed = true;
                break;
            }
            scalars += 1;
            if byte == b'\\' {
                if !valid_escape(self.bytes, self.pos) {
                    self.invalid_escape();
                }
                self.pos += 1;
                if self.peek_byte(0) == Some(b'u') && self.peek_byte(1) == Some(b'{') {
                    while self.pos < self.bytes.len()
                        && !matches!(self.bytes[self.pos], b'}' | b'\'' | b'\n' | b'\r')
                    {
                        self.pos += 1;
                    }
                    if self.peek_byte(0) == Some(b'}') {
                        self.pos += 1;
                    }
                    continue;
                }
                if self.pos >= self.bytes.len() || matches!(self.bytes[self.pos], b'\n' | b'\r') {
                    break;
                }
            }
            self.pos += char_len(self.source, self.pos);
        }
        if !closed {
            self.error(
                Code::UnterminatedString,
                start,
                self.pos,
                "unterminated literal",
            );
        } else if scalars != 1 {
            // lex.char.one-scalar
            self.error(
                Code::InvalidToken,
                start,
                self.pos,
                "a character literal must contain one Unicode scalar value",
            );
        }
        self.tokens
            .push(TokenKind::Char, start, self.pos, self.line);
    }

    fn punctuation_or_error(&mut self) {
        let start = self.pos;
        let first = self.bytes[self.pos];
        let second = self.peek_byte(1);
        let third = self.peek_byte(2);
        let fourth = self.peek_byte(3);
        let (kind, width) = match (first, second, third, fourth) {
            (b'.', Some(b'.'), Some(b'.'), _) => (TokenKind::Ellipsis, 3),
            (b'.', Some(b'.'), Some(b'='), _) => (TokenKind::DotDotEq, 3),
            (b'<', Some(b'<'), Some(b'='), _) => (TokenKind::ShlEq, 3),
            (b'>', Some(b'>'), Some(b'='), _) => (TokenKind::ShrEq, 3),
            (b'*', Some(b'*'), _, _) => (TokenKind::StarStar, 2),
            (b'&', Some(b'&'), _, _) => (TokenKind::AndAnd, 2),
            (b'|', Some(b'|'), _, _) => (TokenKind::OrOr, 2),
            (b'|', Some(b'>'), _, _) => (TokenKind::PipeGt, 2),
            (b'=', Some(b'='), _, _) => (TokenKind::EqEq, 2),
            (b'!', Some(b'='), _, _) => (TokenKind::NotEq, 2),
            (b'<', Some(b'='), _, _) => (TokenKind::LtEq, 2),
            (b'>', Some(b'='), _, _) => (TokenKind::GtEq, 2),
            (b':', Some(b'='), _, _) => (TokenKind::ColonEq, 2),
            (b'-', Some(b'>'), _, _) => (TokenKind::Arrow, 2),
            (b'=', Some(b'>'), _, _) => (TokenKind::FatArrow, 2),
            (b':', Some(b':'), _, _) => (TokenKind::ColonColon, 2),
            (b'+', Some(b'='), _, _) => (TokenKind::PlusEq, 2),
            (b'-', Some(b'='), _, _) => (TokenKind::MinusEq, 2),
            (b'*', Some(b'='), _, _) => (TokenKind::StarEq, 2),
            (b'/', Some(b'='), _, _) => (TokenKind::SlashEq, 2),
            (b'%', Some(b'='), _, _) => (TokenKind::PercentEq, 2),
            (b'&', Some(b'='), _, _) => (TokenKind::AmpEq, 2),
            (b'|', Some(b'='), _, _) => (TokenKind::PipeEq, 2),
            (b'^', Some(b'='), _, _) => (TokenKind::CaretEq, 2),
            (b'<', Some(b'<'), _, _) => (TokenKind::Shl, 2),
            (b'>', Some(b'>'), _, _) => (TokenKind::Shr, 2),
            (b'.', Some(b'.'), _, _) => (TokenKind::DotDot, 2),
            (b'(', _, _, _) => (TokenKind::LParen, 1),
            (b')', _, _, _) => (TokenKind::RParen, 1),
            (b'[', _, _, _) => (TokenKind::LBracket, 1),
            (b']', _, _, _) => (TokenKind::RBracket, 1),
            (b'{', _, _, _) => (TokenKind::LBrace, 1),
            (b'}', _, _, _) => (TokenKind::RBrace, 1),
            (b',', _, _, _) => (TokenKind::Comma, 1),
            (b'.', _, _, _) => (TokenKind::Dot, 1),
            (b':', _, _, _) => (TokenKind::Colon, 1),
            (b';', _, _, _) => (TokenKind::Semicolon, 1),
            (b'+', _, _, _) => (TokenKind::Plus, 1),
            (b'-', _, _, _) => (TokenKind::Minus, 1),
            (b'*', _, _, _) => (TokenKind::Star, 1),
            (b'/', _, _, _) => (TokenKind::Slash, 1),
            (b'%', _, _, _) => (TokenKind::Percent, 1),
            (b'&', _, _, _) => (TokenKind::Amp, 1),
            (b'|', _, _, _) => (TokenKind::Pipe, 1),
            (b'^', _, _, _) => (TokenKind::Caret, 1),
            (b'~', _, _, _) => (TokenKind::Tilde, 1),
            (b'=', _, _, _) => (TokenKind::Eq, 1),
            (b'<', _, _, _) => (TokenKind::Lt, 1),
            (b'>', _, _, _) => (TokenKind::Gt, 1),
            (b'?', _, _, _) => (TokenKind::Question, 1),
            (b'!', _, _, _) => (TokenKind::Bang, 1),
            (b'$', _, _, _) => (TokenKind::Dollar, 1),
            (b'@', _, _, _) => (TokenKind::At, 1),
            _ => (TokenKind::Error, 1),
        };
        self.pos += width;
        if kind == TokenKind::Error && width == 1 {
            self.pos = start + char_len(self.source, start);
        }
        if kind == TokenKind::Error {
            let text = &self.source[start..self.pos];
            if text.starts_with('\u{feff}') {
                self.error(
                    Code::UnexpectedBom,
                    start,
                    self.pos,
                    "a byte-order mark is only allowed at the start of a file",
                );
            } else {
                let message = format!("unexpected character '{text}'");
                self.error(Code::InvalidToken, start, self.pos, message);
            }
        } else if kind == TokenKind::Semicolon {
            self.error(
                Code::ReservedSemicolon,
                start,
                self.pos,
                "semicolon is reserved and cannot separate statements",
            );
        }
        self.tokens.push(kind, start, self.pos, self.line);
    }

    fn peek_byte(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.pos + ahead).copied()
    }

    fn error(&mut self, code: Code, start: usize, end: usize, message: impl Into<String>) {
        self.diagnostics.push(diagnostic(code, start, end, message));
    }

    /// Gives the diagnostic pushed last the one certain fix-it `title`:
    /// `text` inserted at byte `at`.
    fn fix_last(&mut self, title: &str, at: usize, text: &str) {
        if let Some(d) = self.diagnostics.last_mut() {
            let span = Span {
                lo: to_u32(at),
                hi: to_u32(at),
                ..d.primary
            };
            d.fixes.push(hd_diag::DiagnosticFix {
                message: title.to_owned(),
                safety: hd_diag::FixSafety::Exact,
                edits: vec![(span, text.to_owned())],
            });
        }
    }

    /// Whether only spaces and tabs precede the cursor on its line.
    fn in_indentation(&self) -> bool {
        self.bytes[..self.pos]
            .iter()
            .rev()
            .find(|byte| !matches!(byte, b' ' | b'\t'))
            .is_none_or(|byte| matches!(byte, b'\n' | b'\r'))
    }

    /// The escape at the cursor (a backslash) is not one the language has.
    fn invalid_escape(&mut self) {
        let end = (self.pos + 2).min(self.bytes.len());
        let message = if self.peek_byte(1) == Some(b'u') {
            "invalid Unicode escape sequence".to_owned()
        } else {
            let next = self.source[self.pos + 1..]
                .chars()
                .next()
                .filter(|ch| !ch.is_control());
            let shown = next.map_or(String::new(), |ch| ch.to_string());
            format!("invalid escape sequence '\\{shown}'")
        };
        self.error(Code::InvalidEscape, self.pos, end, message);
    }
}

fn build_lines(source: &[u8], tokens: &mut TokenBuf) {
    let mut start = 0;
    loop {
        let mut end = start;
        let mut indent = 0_usize;
        let mut flags = 0;
        let mut leading = true;
        while end < source.len() && !matches!(source[end], b'\n' | b'\r') {
            let byte = source[end];
            if leading && byte == b' ' {
                indent += 1;
            } else {
                leading = false;
            }
            if !byte.is_ascii() {
                flags |= LineFlags::NON_ASCII;
            } else if byte == b'\t' {
                flags |= LineFlags::HAS_TAB;
            }
            end += 1;
        }
        tokens.line_start.push(to_u32(start));
        tokens.line_tok.push(TokenIdx::from_raw(NONE));
        tokens
            .line_indent
            .push(indent.try_into().unwrap_or(u16::MAX));
        tokens.line_flags.push(LineFlags(flags));
        if end == source.len() {
            break;
        }
        start = end + usize::from(source[end] == b'\r' && source.get(end + 1) == Some(&b'\n')) + 1;
        if start > source.len() {
            break;
        }
    }
}

fn line_is_blank(source: &[u8], line: usize, starts: &[u32]) -> bool {
    let start = starts[line] as usize;
    let end = starts
        .get(line + 1)
        .map_or(source.len(), |value| *value as usize);
    source[start..end].iter().all(u8::is_ascii_whitespace)
}

/// The reserved-word token of an identifier's text, if it is reserved.
#[must_use]
pub fn keyword(text: &str) -> Option<TokenKind> {
    Some(match text {
        "Self" => TokenKind::KwSelfType,
        "break" => TokenKind::KwBreak,
        "continue" => TokenKind::KwContinue,
        "dyn" => TokenKind::KwDyn,
        "else" => TokenKind::KwElse,
        "enum" => TokenKind::KwEnum,
        "false" => TokenKind::KwFalse,
        "fn" => TokenKind::KwFn,
        "for" => TokenKind::KwFor,
        "if" => TokenKind::KwIf,
        "impl" => TokenKind::KwImpl,
        "in" => TokenKind::KwIn,
        "is" => TokenKind::KwIs,
        "let" => TokenKind::KwLet,
        "match" => TokenKind::KwMatch,
        "mut" => TokenKind::KwMut,
        "pass" => TokenKind::KwPass,
        "pub" => TokenKind::KwPub,
        "return" => TokenKind::KwReturn,
        "self" => TokenKind::KwSelfValue,
        "struct" => TokenKind::KwStruct,
        "tests" => TokenKind::KwTests,
        "trait" => TokenKind::KwTrait,
        "true" => TokenKind::KwTrue,
        "type" => TokenKind::KwType,
        "while" => TokenKind::KwWhile,
        _ => return None,
    })
}

fn is_ident_start_byte(byte: u8, source: &str, pos: usize) -> bool {
    byte == b'_'
        || byte.is_ascii_alphabetic()
        || (!byte.is_ascii() && source[pos..].chars().next().is_some_and(is_xid_start))
}

fn valid_escape(source: &[u8], pos: usize) -> bool {
    match source.get(pos + 1).copied() {
        Some(b'\\' | b'"' | b'\'' | b'n' | b'r' | b't' | b'0' | b'$') => true,
        Some(b'u') => {
            let mut at = pos + 2;
            if source.get(at) != Some(&b'{') {
                return false;
            }
            at += 1;
            let first = at;
            // At most six hex digits, so the value fits a u32 as it grows.
            let mut value = 0_u32;
            while let Some(digit) = source
                .get(at)
                .and_then(|&byte| char::from(byte).to_digit(16))
                .filter(|_| at - first < 6)
            {
                value = value * 16 + digit;
                at += 1;
            }
            at > first && source.get(at) == Some(&b'}') && char::from_u32(value).is_some()
        }
        _ => false,
    }
}

fn char_len(source: &str, pos: usize) -> usize {
    source[pos..].chars().next().map_or(1, char::len_utf8)
}

fn diagnostic(code: Code, start: usize, end: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(
        code,
        Span {
            file: FileId::from_raw(0),
            lo: to_u32(start),
            hi: to_u32(end),
        },
        message,
    )
}

fn to_u32(value: usize) -> u32 {
    value.try_into().unwrap_or(u32::MAX - 1)
}

#[cfg(test)]
mod tests {
    use super::{CommentKind, LineFlags, TokenKind, lex};
    use hd_base::TokenIdx;
    use hd_diag::Code;

    #[test]
    fn identifier_symbols_use_the_run_interner_and_raw_spelling() {
        let source = "name `name` Self self `type` café name + 1";
        let mut tokens = lex(source.as_bytes()).tokens;
        assert_eq!(tokens.symbols, [] as [hd_base::Symbol; 0]);
        let syms = hd_intern::ShardedInterner::default();
        syms.intern("already present");
        tokens.intern_symbols(source, &syms);
        assert_eq!(tokens.symbols.len(), tokens.len());
        let names: Vec<_> = (0..tokens.len())
            .map(|i| {
                tokens
                    .symbol(TokenIdx::from_raw(u32::try_from(i).unwrap()))
                    .map(|s| syms.resolve(s))
            })
            .collect();
        assert_eq!(
            names,
            [
                Some("name"),
                Some("name"),
                Some("Self"),
                Some("self"),
                Some("type"),
                Some("café"),
                Some("name"),
                None,
                None,
            ]
        );
        assert_eq!(tokens.symbols[0], tokens.symbols[1]);
        assert_eq!(tokens.symbols[0], tokens.symbols[6]);
        assert_eq!(tokens.symbol(TokenIdx::NONE), None);
    }

    #[test]
    fn token_symbols_are_populated_for_each_owning_interner() {
        let source = "name";
        let mut first = lex(source.as_bytes()).tokens;
        let mut second = first.clone();
        let a = hd_intern::ShardedInterner::default();
        let b = hd_intern::ShardedInterner::default();
        b.intern("another symbol");
        first.intern_symbols(source, &a);
        second.intern_symbols(source, &b);
        assert_ne!(first.symbols[0], second.symbols[0]);
        assert_eq!(a.resolve(first.symbols[0]), source);
        assert_eq!(b.resolve(second.symbols[0]), source);
    }

    #[test]
    fn duration_units_and_radix_numbers_remain_unambiguous() {
        let source = "500ms 30s 1_500ms 90min 1h 0xffB ms min";
        let lexed = lex(source.as_bytes());
        assert_eq!(lexed.diagnostics, [] as [hd_diag::Diagnostic; 0]);
        assert_eq!(lexed.tokens.reconstruct(source), source);
        assert_eq!(
            lexed.tokens.kind,
            [
                TokenKind::Number,
                TokenKind::Number,
                TokenKind::Number,
                TokenKind::Number,
                TokenKind::Number,
                TokenKind::Number,
                TokenKind::Ident,
                TokenKind::Ident
            ]
        );
        assert!(
            lex(b"0xFF_u8")
                .diagnostics
                .iter()
                .any(|d| d.code == Code::InvalidToken)
        );
    }

    /// `lex.lifetime.form`: a closing `'` makes a character literal.
    #[test]
    fn an_apostrophe_name_without_a_closing_quote_is_a_lifetime() {
        for (source, kinds, bad) in [
            ("'a'", &[TokenKind::Char][..], false),
            ("'\\n'", &[TokenKind::Char], false),
            ("'_'", &[TokenKind::Char], false),
            ("'a", &[TokenKind::Lifetime], false),
            ("'ab", &[TokenKind::Lifetime], false),
            (
                "&'a mut T",
                &[
                    TokenKind::Amp,
                    TokenKind::Lifetime,
                    TokenKind::KwMut,
                    TokenKind::Ident,
                ],
                false,
            ),
            (
                "['a, T]",
                &[
                    TokenKind::LBracket,
                    TokenKind::Lifetime,
                    TokenKind::Comma,
                    TokenKind::Ident,
                    TokenKind::RBracket,
                ],
                false,
            ),
            ("'ab'", &[TokenKind::Char], true),
            ("' '", &[TokenKind::Char], false),
        ] {
            let lexed = lex(source.as_bytes());
            assert_eq!(lexed.tokens.kind, kinds, "{source}");
            assert_eq!(
                !lexed.diagnostics.is_empty(),
                bad,
                "{source}: {:?}",
                lexed.diagnostics
            );
            assert_eq!(lexed.tokens.reconstruct(source), source);
        }
    }

    #[test]
    fn lexes_losslessly() {
        let source = include_str!("lexer_lossless.hd");
        let lexed = lex(source.as_bytes());
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(lexed.tokens.reconstruct(source), source);
        assert_eq!(
            lexed.tokens.com_kind,
            [CommentKind::Doc, CommentKind::Plain]
        );
        assert!(lexed.tokens.kind.contains(&TokenKind::KwFn));
    }

    #[test]
    fn a_raw_identifier_is_one_token_even_for_a_reserved_word() {
        let source = "`type` `name` `_x` `\u{e9}t\u{e9}`";
        let lexed = lex(source.as_bytes());
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(lexed.tokens.kind, [TokenKind::RawIdent; 4]);
        let first = TokenIdx::from_raw(0);
        assert_eq!(lexed.tokens.text(first, source), "`type`");
    }

    #[test]
    fn defer_is_an_identifier() {
        let lexed = lex(b"defer");
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(lexed.tokens.kind, [TokenKind::Ident]);
    }

    #[test]
    fn a_bad_raw_identifier_is_an_invalid_token() {
        for source in ["``", "`x", "`1a`", "`a b`", "`_`"] {
            let lexed = lex(source.as_bytes());
            assert!(
                lexed
                    .diagnostics
                    .iter()
                    .any(|d| d.code == Code::InvalidToken),
                "{source}: {:?}",
                lexed.diagnostics
            );
        }
    }

    #[test]
    fn mixed_script_identifiers_remain_valid_without_lexical_advice() {
        for source in ["аbc", "aαя", "`аbc`", "日本a"] {
            let lexed = lex(source.as_bytes());
            assert!(
                lexed.diagnostics.is_empty(),
                "{source}: {:?}",
                lexed.diagnostics
            );
            assert!(matches!(
                lexed.tokens.kind.as_slice(),
                [TokenKind::Ident | TokenKind::RawIdent]
            ));
        }
    }

    #[test]
    fn recognizes_longest_operators_and_dyn() {
        let source = "dyn Show ...= ..= >>= **=";
        let kinds = lex(source.as_bytes()).tokens.kind;
        assert_eq!(
            kinds,
            [
                TokenKind::KwDyn,
                TokenKind::Ident,
                TokenKind::Ellipsis,
                TokenKind::Eq,
                TokenKind::DotDotEq,
                TokenKind::ShrEq,
                TokenKind::StarStar,
                TokenKind::Eq
            ]
        );
    }

    #[test]
    fn the_first_colon_at_bracket_depth_zero_starts_a_raw_format_spec() {
        let spec = |source: &str| {
            let lexed = lex(source.as_bytes());
            assert!(
                lexed.diagnostics.is_empty(),
                "{source}: {:?}",
                lexed.diagnostics
            );
            assert_eq!(lexed.tokens.reconstruct(source), source);
            (0..lexed.tokens.len())
                .filter(|&i| lexed.tokens.kind[i] == TokenKind::FormatSpec)
                .map(|i| {
                    source[lexed.tokens.start[i] as usize..lexed.tokens.end[i] as usize].to_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(spec("\"${x:>8.2} ${y:#x}\""), [":>8.2", ":#x"]);
        // `#` and `"` in a spec are text; the nested string has its own spec.
        assert_eq!(spec("\"${f(\"${a:<3}\"):\"^9}\""), [":<3", ":\"^9"]);
        assert_eq!(spec("\"${x:::>8}\""), [":>8"]);
        for none in [
            "\"${T::zero()}\"",
            "\"${f(fn(x): x + 1)}\"",
            "\"${xs[a.b(fn(): 1)]}\"",
            "\"${P { x: 1 }}\"",
            "\"$host:$port\"",
            "\"a: ${b}\"",
        ] {
            assert_eq!(spec(none), Vec::<String>::new(), "{none}");
        }
        // A spec never crosses a line.
        assert_ne!(
            lex(b"\"${x:>8\n}\"").diagnostics,
            [] as [hd_diag::Diagnostic; 0]
        );
    }

    #[test]
    fn lexes_multiline_raw_and_nested_interpolation_strings() {
        let source = "\"\"\"first\nsecond\"\"\" r\"\\q\" \"outer ${call(\"inner ${x}\")}\"";
        let lexed = lex(source.as_bytes());
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert_eq!(
            lexed.tokens.kind,
            [
                TokenKind::String,
                TokenKind::String,
                TokenKind::StrHead,
                TokenKind::Ident,
                TokenKind::LParen,
                TokenKind::StrHead,
                TokenKind::Ident,
                TokenKind::StrTail,
                TokenKind::RParen,
                TokenKind::StrTail
            ]
        );
        assert_eq!(lexed.tokens.reconstruct(source), source);
        assert_ne!(
            lexed.tokens.line_flags[1].0 & LineFlags::CONTINUES_STRING,
            0
        );
    }

    #[test]
    fn lexes_every_number_family() {
        let source = "0 1_000 0b1010 0o755 0xCAFE 1.25 6e23 9.0e-2";
        let lexed = lex(source.as_bytes());
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        assert!(
            lexed
                .tokens
                .kind
                .iter()
                .all(|kind| *kind == TokenKind::Number)
        );
    }

    #[test]
    fn radix_prefixes_lex_in_both_cases_with_a_separator() {
        for source in [
            "0b1010",
            "0B1010",
            "0o755",
            "0O755",
            "0xCAFE",
            "0Xcafe",
            "0b_1010_0110",
            "0B_1",
            "0o_7_5",
            "0O_7",
            "0x_FF_FF_00",
            "0X_a",
        ] {
            let lexed = lex(source.as_bytes());
            assert!(
                lexed.diagnostics.is_empty(),
                "{source}: {:?}",
                lexed.diagnostics
            );
            assert_eq!(lexed.tokens.kind, [TokenKind::Number], "{source}");
        }
    }

    #[test]
    fn a_bad_radix_literal_is_an_error() {
        let cases = [
            ("0o8", "syntax-error"),
            ("0O8", "syntax-error"),
            ("0x", "syntax-error"),
            ("0X", "syntax-error"),
            ("0b2", "syntax-error"),
            ("0B2", "syntax-error"),
            ("0b1z", "syntax-error"),
            ("0b12", "syntax-error"),
            ("0x1fs", "syntax-error"),
            ("0x_", "invalid-token"),
            ("0b__1", "invalid-token"),
            ("0O7_", "invalid-token"),
        ];
        for (source, code) in cases {
            let lexed = lex(source.as_bytes());
            assert!(
                lexed.diagnostics.iter().any(|d| d.code.as_str() == code),
                "{source}: {:?}",
                lexed.diagnostics
            );
        }
    }

    #[test]
    fn records_comment_only_lines_and_tabs() {
        let source = "# plain\n    # indented\n\tname\n";
        let lexed = lex(source.as_bytes());
        assert!(lexed.tokens.line_tok[0].get().is_none());
        assert!(lexed.tokens.line_tok[1].get().is_none());
        assert_eq!(lexed.tokens.line_indent[1], 4);
        assert_ne!(lexed.tokens.line_flags[2].0 & LineFlags::HAS_TAB, 0);
        assert!(
            lexed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_str() == "tab-whitespace")
        );
    }

    #[test]
    fn a_file_at_the_size_limit_lexes_and_one_byte_more_is_too_large() {
        let limit = hd_base::limits::FILE_SIZE as usize;
        // One comment line of `limit` bytes.
        let mut source = vec![b'x'; limit];
        source[0] = b'#';
        let at = lex(&source);
        assert!(at.diagnostics.is_empty(), "{:?}", at.diagnostics);
        assert_eq!(at.tokens.com_kind.len(), 1);
        source.push(b'x');
        let past = lex(&source);
        let codes: Vec<&str> = past.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["file-too-large"]);
        assert!(past.tokens.is_empty());
    }

    #[test]
    fn unterminated_string_is_an_error_token() {
        let lexed = lex(b"\"unfinished");
        assert_eq!(lexed.tokens.kind, [TokenKind::Error]);
        assert!(
            lexed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_str() == "unterminated-string")
        );
    }
}

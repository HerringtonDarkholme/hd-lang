//! A file's tokens, as the hd lexer (`selfhost/src/syntax/lexer.hd`) gives
//! them, one column a field ([`crate::columns`]).

use hd_base::TokenIdx;
use hd_diag::Diagnostic;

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
    pub const HAS_TAB: u8 = 2;
    pub const CONTINUES_STRING: u8 = 4;
}

#[derive(Clone, Debug, Default)]
pub struct TokenBuf {
    pub kind: Vec<TokenKind>,
    pub start: Vec<u32>,
    pub end: Vec<u32>,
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
    /// An empty file's: one line, and no token.
    pub(crate) fn of_empty_file() -> TokenBuf {
        TokenBuf {
            line_start: vec![0],
            line_tok: vec![TokenIdx::NONE],
            line_indent: vec![0],
            line_flags: vec![LineFlags(0)],
            ..TokenBuf::default()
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
}

#[derive(Clone, Debug, Default)]
pub struct Lexed {
    pub tokens: TokenBuf,
    pub diagnostics: Vec<Diagnostic>,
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

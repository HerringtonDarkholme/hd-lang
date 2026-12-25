//! Syntax classes for hd source, one line at a time: the token classes
//! the website's code blocks, the playground and the REPL color
//! (`website/src/highlight.ts`), and the HTML `hd doc` writes.
//! `selfhost/src/syntax/highlight.hd` finds them; this is what it gives.

/// A highlighted token's class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Keyword,
    Literal,
    Type,
    Function,
    Number,
    Str,
    Interpolation,
    Comment,
}

impl Class {
    /// The class numbered `n` by the hd stage: their order here.
    #[must_use]
    pub fn of(n: u8) -> Option<Class> {
        const ALL: [Class; 8] = [
            Class::Keyword,
            Class::Literal,
            Class::Type,
            Class::Function,
            Class::Number,
            Class::Str,
            Class::Interpolation,
            Class::Comment,
        ];
        ALL.get(usize::from(n)).copied()
    }

    /// The class's name, as the website's `hl-` classes spell it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Class::Keyword => "keyword",
            Class::Literal => "literal",
            Class::Type => "type",
            Class::Function => "function",
            Class::Number => "number",
            Class::Str => "string",
            Class::Interpolation => "interpolation",
            Class::Comment => "comment",
        }
    }
}

/// A line's highlighting, as byte ranges in source order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spans {
    /// The coloured spans, disjoint.
    pub colored: Vec<(usize, usize, Class)>,
    /// The operators of several characters, which a renderer keeps
    /// together and does not colour.
    pub operators: Vec<(usize, usize)>,
}

/// The highlighting of `line`, by the lexer that [`crate::install_lexer`]
/// gave. None when it fails, since colors are no reason to stop.
#[must_use]
pub fn spans(line: &str) -> Spans {
    crate::texts::installed()
        .and_then(|lexer| (lexer.highlight)(line))
        .unwrap_or_default()
}

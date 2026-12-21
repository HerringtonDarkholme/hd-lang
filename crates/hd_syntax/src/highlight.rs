//! Syntax classes for hd source, one line at a time: the token classes
//! the website's code blocks, the playground and the REPL color
//! (`website/src/highlight.ts`), and the HTML `hd doc` writes. It lexes
//! the line and does not parse, so it is tolerant of partial input: an
//! unterminated string or interpolation colors to the end of the line.

use hd_base::SliceSort as _;

use crate::TokenKind as T;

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

const PRIMITIVE_TYPES: &[&str] = &[
    "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "usize", "f32", "f64", "bool", "char",
    "string", "void", "never",
];

/// The coloured spans of `line`, ordered and disjoint, as byte ranges.
#[must_use]
pub fn spans(line: &str) -> Vec<(usize, usize, Class)> {
    spans_with_operators(line, |_, _| {})
}

/// Like `spans`, reporting multi-character punctuation in source order so
/// renderers can keep it together without coloring it or lexing twice.
#[must_use]
pub fn spans_with_operators(
    line: &str,
    mut operator: impl FnMut(usize, usize),
) -> Vec<(usize, usize, Class)> {
    let lexed = crate::lex(line.as_bytes());
    let tokens = &lexed.tokens;
    let mut found: Vec<(usize, usize, Class)> = Vec::new();
    for (&lo, &hi) in tokens.com_start.iter().zip(&tokens.com_end) {
        found.push((lo as usize, hi as usize, Class::Comment));
    }
    for i in 0..tokens.len() {
        let (lo, hi) = (tokens.start[i] as usize, tokens.end[i] as usize);
        let Some(text) = line.get(lo..hi) else {
            continue;
        };
        let class = match tokens.kind[i] {
            T::Number => Class::Number,
            // A format spec, `:>8.2`, is interpolation syntax.
            T::FormatSpec => Class::Interpolation,
            T::Char => Class::Str,
            T::String | T::StrHead | T::StrMid | T::StrTail => {
                string_spans(tokens.kind[i], lo, text, &mut found);
                continue;
            }
            // An unterminated string is an error token that runs to the end
            // of the line.
            T::Error
                if text
                    .trim_start_matches(|c: char| c.is_alphabetic())
                    .starts_with('"') =>
            {
                string_spans(T::String, lo, text, &mut found);
                continue;
            }
            T::KwTrue | T::KwFalse | T::KwSelfValue | T::KwSelfType => Class::Literal,
            T::Ident => match word_class(line, lo, hi) {
                Some(class) => class,
                None => continue,
            },
            kind if kind.is_keyword() => Class::Keyword,
            kind if kind != T::Error
                && text.len() > 1
                && text.bytes().all(|b| b.is_ascii_punctuation()) =>
            {
                operator(lo, hi);
                continue;
            }
            _ => continue,
        };
        found.push((lo, hi, class));
    }
    found.sort_stable_by_key(|&(lo, _, _)| lo);
    found
}

/// The spans of one string piece at `base`: text, and the `${`, `}` and
/// `$name` that mark interpolation.
fn string_spans(kind: T, base: usize, text: &str, found: &mut Vec<(usize, usize, Class)>) {
    let mut from = 0;
    let mut to = text.len();
    if matches!(kind, T::StrMid | T::StrTail) && text.starts_with('}') {
        found.push((base, base + 1, Class::Interpolation));
        from = 1;
    }
    let mut tail = None;
    if matches!(kind, T::StrHead | T::StrMid) && text.ends_with("${") {
        to -= 2;
        tail = Some((base + to, base + to + 2, Class::Interpolation));
    }
    let body = &text[from..to];
    let mut text_start = from;
    let mut chars = body.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == '$' {
            let name = i + 1;
            let len: usize = body[name..]
                .char_indices()
                .take_while(|&(j, n)| {
                    if j == 0 {
                        n.is_alphabetic() || n == '_'
                    } else {
                        n.is_alphanumeric() || n == '_'
                    }
                })
                .map(|(_, n)| n.len_utf8())
                .sum();
            if len > 0 {
                let (lo, hi) = (from + i, from + name + len);
                found.push((base + text_start, base + lo, Class::Str));
                found.push((base + lo, base + hi, Class::Interpolation));
                text_start = hi;
                while chars.peek().is_some_and(|&(j, _)| j < hi - from) {
                    chars.next();
                }
            }
        }
    }
    found.push((base + text_start, base + to, Class::Str));
    found.extend(tail);
}

/// The class of the identifier at `lo..hi`: a contextual keyword, a type,
/// a function name (before a call), or none.
fn word_class(line: &str, lo: usize, hi: usize) -> Option<Class> {
    let word = &line[lo..hi];
    if contextual_keyword(line, lo, hi) {
        return Some(Class::Keyword);
    }
    if PRIMITIVE_TYPES.contains(&word) || word.chars().next().is_some_and(char::is_uppercase) {
        return Some(Class::Type);
    }
    let rest = line[hi..].trim_start();
    let calls = rest.starts_with('(')
        || rest
            .strip_prefix('[')
            .and_then(|r| r.split_once(']'))
            .is_some_and(|(_, r)| r.trim_start().starts_with('('));
    calls.then_some(Class::Function)
}

/// The words that are keywords only in a place: `use`, `super` and `as` in
/// a use declaration, a provider word after `$.`, and `derive` after `@`.
fn contextual_keyword(line: &str, lo: usize, hi: usize) -> bool {
    let word = &line[lo..hi];
    let before = &line[..lo];
    match word {
        "using" if before.trim().is_empty() => {
            let after = line[hi..].strip_prefix('!').unwrap_or(&line[hi..]);
            after.starts_with(char::is_whitespace)
                && after
                    .trim_start()
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_')
        }
        "use" => {
            before.ends_with("$.") || (use_declaration(line) && matches!(before.trim(), "" | "pub"))
        }
        "with" | "context" | "Context" => before.ends_with("$."),
        "derive" => before.ends_with('@'),
        "super" | "as" => use_declaration(line),
        _ => false,
    }
}

/// Whether `line` is a use declaration: `use` or `pub use`, then a root.
fn use_declaration(line: &str) -> bool {
    let rest = line.trim_start();
    let rest = rest
        .strip_prefix("pub")
        .filter(|r| r.starts_with(char::is_whitespace))
        .map_or(rest, str::trim_start);
    let Some(rest) = rest
        .strip_prefix("use")
        .filter(|r| r.starts_with(char::is_whitespace))
    else {
        return false;
    };
    let rest = rest.trim_start();
    let root_len = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    matches!(&rest[..root_len], "pkg" | "std" | "dep" | "self" | "super")
}

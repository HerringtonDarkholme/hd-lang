//! The format spec of an interpolation, `${x:>8.2}`: Rust's grammar
//! `[[fill]align][+][#][0][width][,][.precision][letter]`
//! (`lex.interp.spec`). The lexer scans it raw; the parser checks its
//! grammar here and the checker reads the same fields against the value's
//! type. One left-to-right pass over the spec's scalars, as Rust's
//! `rustc_parse_format::Parser::format` reads one, with no backtracking.

/// Where the fill goes when the text is shorter than the width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A width or precision: digits, or `$name`, a `usize` binding read at
/// run time. `Name` holds the identifier's byte range in the spec text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    Literal(u32),
    Name(u32, u32),
}

/// A type letter: `x`, `X`, `o` or `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Letter {
    LowerHex,
    UpperHex,
    Octal,
    Binary,
}

impl Letter {
    #[must_use]
    pub const fn radix(self) -> u32 {
        match self {
            Self::LowerHex | Self::UpperHex => 16,
            Self::Octal => 8,
            Self::Binary => 2,
        }
    }
}

/// The fields of one spec, each `None` or `false` when it is absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatSpec {
    pub fill: Option<char>,
    pub align: Option<Align>,
    pub plus: bool,
    pub alternate: bool,
    pub zero: bool,
    pub width: Option<Count>,
    pub group: bool,
    pub precision: Option<Count>,
    pub letter: Option<Letter>,
}

/// The greatest precision, as `to_fixed` allows (`lex.interp.spec.precision-max`).
pub const PRECISION_MAX: u32 = 100;

/// The grammar, as each error message states it.
pub const GRAMMAR: &str = "[[fill]align][+][#][0][width][,][.precision][x|X|o|b]";

const fn align_of(c: char) -> Option<Align> {
    match c {
        '<' => Some(Align::Left),
        '^' => Some(Align::Center),
        '>' => Some(Align::Right),
        _ => None,
    }
}

/// Parses `text`, the spec after its `:`. An error is the byte offset in
/// `text` where the grammar stops and a message naming what was found.
///
/// # Errors
/// When `text` is empty or does not follow [`GRAMMAR`].
pub fn parse(text: &str) -> Result<FormatSpec, (usize, String)> {
    if text.is_empty() {
        return Err((
            0,
            "an empty format spec; write the interpolation with no ':'".to_owned(),
        ));
    }
    let mut spec = FormatSpec::default();
    let mut chars = text.char_indices().peekable();
    let mut first = text.chars();
    let (c0, c1) = (first.next(), first.next());
    if let (Some(fill), Some(align)) = (c0, c1.and_then(align_of)) {
        if matches!(fill, '{' | '}') {
            return Err((0, format!("'{fill}' cannot be a fill character")));
        }
        spec.fill = Some(fill);
        spec.align = Some(align);
        chars.next();
        chars.next();
    } else if let Some(align) = c0.and_then(align_of) {
        spec.align = Some(align);
        chars.next();
    }
    spec.plus = flag(&mut chars, '+');
    spec.alternate = flag(&mut chars, '#');
    spec.zero = flag(&mut chars, '0');
    spec.width = count(text, &mut chars, "width")?;
    spec.group = flag(&mut chars, ',');
    if flag(&mut chars, '.') {
        let at = chars.peek().map_or(text.len(), |&(i, _)| i);
        let precision = count(text, &mut chars, "precision")?
            .ok_or_else(|| (at, "expected a precision after '.'".to_owned()))?;
        // `lex.interp.spec.precision-max`, the limit of `to_fixed`.
        if matches!(precision, Count::Literal(n) if n > PRECISION_MAX) {
            return Err((at, format!("a precision is at most {PRECISION_MAX}")));
        }
        spec.precision = Some(precision);
    }
    spec.letter = match chars.peek().map(|&(_, c)| c) {
        Some('x') => Some(Letter::LowerHex),
        Some('X') => Some(Letter::UpperHex),
        Some('o') => Some(Letter::Octal),
        Some('b') => Some(Letter::Binary),
        _ => None,
    };
    if spec.letter.is_some() {
        chars.next();
    }
    match chars.next() {
        None => Ok(spec),
        Some((at, c)) => Err((
            at,
            format!("unexpected '{c}' in a format spec; the form is {GRAMMAR}"),
        )),
    }
}

type Cursor<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

fn flag(chars: &mut Cursor<'_>, c: char) -> bool {
    chars.next_if(|&(_, x)| x == c).is_some()
}

/// Digits or `$name` at the cursor, if any.
fn count(text: &str, chars: &mut Cursor<'_>, what: &str) -> Result<Option<Count>, (usize, String)> {
    let Some(&(start, c)) = chars.peek() else {
        return Ok(None);
    };
    if c.is_ascii_digit() {
        let mut end = start;
        while let Some((i, d)) = chars.next_if(|&(_, d)| d.is_ascii_digit()) {
            end = i + d.len_utf8();
        }
        // A literal is a `usize` of the 32-bit targets (`lex.interp.spec.count`).
        return text[start..end]
            .parse::<u32>()
            .map(|n| Some(Count::Literal(n)))
            .map_err(|_| (start, format!("a literal {what} must fit in 32 bits")));
    }
    if c != '$' {
        return Ok(None);
    }
    chars.next();
    let name = start + 1;
    if chars
        .next_if(|&(_, x)| x == '_' || unicode_ident::is_xid_start(x))
        .is_none()
    {
        return Err((name, format!("expected a name after '$' in the {what}")));
    }
    let mut end = text.len();
    while chars
        .next_if(|&(_, x)| unicode_ident::is_xid_continue(x))
        .is_some()
    {}
    if let Some(&(i, _)) = chars.peek() {
        end = i;
    }
    let offset = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok(Some(Count::Name(offset(name), offset(end))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_part_in_order() {
        let spec = parse("*^+#010,.3x").expect("spec");
        assert_eq!(spec.fill, Some('*'));
        assert_eq!(spec.align, Some(Align::Center));
        assert!(spec.plus && spec.alternate && spec.zero && spec.group);
        assert_eq!(spec.width, Some(Count::Literal(10)));
        assert_eq!(spec.precision, Some(Count::Literal(3)));
        assert_eq!(spec.letter, Some(Letter::LowerHex));
        assert_eq!(
            parse(".100").expect("spec").precision,
            Some(Count::Literal(100))
        );
        let spec = parse(">$w.$p").expect("spec");
        assert_eq!(spec.width, Some(Count::Name(2, 3)));
        assert_eq!(spec.precision, Some(Count::Name(5, 6)));
        // An align character is a fill when an align follows it.
        assert_eq!(parse("<<").expect("spec").fill, Some('<'));
        assert_eq!(parse("日>4").expect("spec").fill, Some('日'));
        // `08` is the zero flag and a width of 8.
        let spec = parse("08").expect("spec");
        assert!(spec.zero);
        assert_eq!(spec.width, Some(Count::Literal(8)));
    }

    #[test]
    fn rejects_what_the_grammar_does_not_name() {
        for (text, at) in [
            ("", 0),
            ("?", 0),
            ("e", 0),
            (">8.", 3),
            ("x+", 1),
            ("$", 1),
            ("}<4", 0),
            ("99999999999", 0),
            ("-5", 0),
            (".101", 1),
        ] {
            assert_eq!(parse(text).map_err(|e| e.0), Err(at), "{text}");
        }
    }
}

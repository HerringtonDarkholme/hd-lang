//! Positions as the protocol counts them: a 0-based
//! line and a 0-based offset in the line, counted in the units of the
//! position encoding the session agreed on. Lines end at LF, as the
//! compiler counts them.

use ls_types::{Position, PositionEncodingKind, Range};

/// A position encoding (LSP 3.17 `PositionEncodingKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
    Utf32,
}

impl Encoding {
    /// The protocol's name for it.
    #[must_use]
    pub fn kind(self) -> PositionEncodingKind {
        match self {
            Encoding::Utf8 => PositionEncodingKind::UTF8,
            Encoding::Utf16 => PositionEncodingKind::UTF16,
            Encoding::Utf32 => PositionEncodingKind::UTF32,
        }
    }

    /// The encoding a client offers that the server takes: UTF-8, the
    /// compiler's own, when offered, else UTF-32, else the protocol's
    /// default, UTF-16.
    #[must_use]
    pub fn choose(offered: &[PositionEncodingKind]) -> Encoding {
        for e in [Encoding::Utf8, Encoding::Utf32] {
            if offered.contains(&e.kind()) {
                return e;
            }
        }
        Encoding::Utf16
    }

    fn units(self, c: char) -> usize {
        match self {
            Encoding::Utf8 => c.len_utf8(),
            Encoding::Utf16 => c.len_utf16(),
            Encoding::Utf32 => 1,
        }
    }
}

/// Where a text's lines start: one pass over the text, then each lookup is
/// an index and a walk over one line.
pub struct Lines<'t> {
    text: &'t str,
    starts: Vec<usize>,
}

impl<'t> Lines<'t> {
    #[must_use]
    pub fn new(text: &'t str) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, b)| b == b'\n')
                .map(|(i, _)| i + 1),
        );
        Lines { text, starts }
    }

    /// The text of 0-based `line`, without its LF; empty past the end.
    fn line(&self, line: usize) -> &'t str {
        let Some(&start) = self.starts.get(line) else {
            return "";
        };
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        &self.text[start..end]
    }

    /// The position of a 1-based line and a 1-based column counted in
    /// characters, as the compiler's diagnostics locate a span.
    #[must_use]
    pub fn position(&self, line: usize, column: usize, encoding: Encoding) -> Position {
        let row = line.saturating_sub(1);
        let character = self
            .line(row)
            .chars()
            .take(column.saturating_sub(1))
            .map(|c| encoding.units(c))
            .sum::<usize>();
        Position {
            line: u32::try_from(row).unwrap_or(u32::MAX),
            character: u32::try_from(character).unwrap_or(u32::MAX),
        }
    }

    /// The position of byte `offset`, at most the text's end; an offset
    /// inside a character is that character's start.
    #[must_use]
    pub fn at(&self, offset: usize, encoding: Encoding) -> Position {
        let offset = offset.min(self.text.len());
        let row = self.starts.partition_point(|&s| s <= offset) - 1;
        let character = self.text[self.starts[row]..]
            .char_indices()
            .take_while(|&(i, _)| self.starts[row] + i < offset)
            .map(|(_, c)| encoding.units(c))
            .sum::<usize>();
        Position {
            line: u32::try_from(row).unwrap_or(u32::MAX),
            character: u32::try_from(character).unwrap_or(u32::MAX),
        }
    }

    /// The byte offset of a protocol position. A line past the end is the
    /// text's end; an offset past the line's end is the line's end, as the
    /// protocol says; one inside a character is that character's start.
    #[must_use]
    pub fn offset(&self, p: Position, encoding: Encoding) -> usize {
        let Some(&start) = self.starts.get(p.line as usize) else {
            return self.text.len();
        };
        let mut left = p.character as usize;
        let mut at = start;
        for c in self.line(p.line as usize).chars() {
            let n = encoding.units(c);
            if left < n {
                break;
            }
            left -= n;
            at += c.len_utf8();
        }
        at
    }
}

/// Applies one `didChange` content change: `range` replaced by `text`, or
/// the whole document when there is no range. Cost: linear in the
/// document, for its line starts and the splice.
pub fn apply_change(document: &mut String, range: Option<Range>, text: &str, encoding: Encoding) {
    let Some(range) = range else {
        text.clone_into(document);
        return;
    };
    let lines = Lines::new(document);
    let start = lines.offset(range.start, encoding);
    let end = lines.offset(range.end, encoding).max(start);
    document.replace_range(start..end, text);
}

#[cfg(test)]
mod tests {
    use super::{Encoding, Lines, apply_change};
    use ls_types::{Position, Range};

    #[test]
    fn columns_convert_in_each_encoding() {
        let text = "ab\n\u{e9}\u{1F600}x\n";
        let lines = Lines::new(text);
        // `x` is the third character of line 2.
        let at = |e| lines.position(2, 3, e);
        assert_eq!(
            at(Encoding::Utf8),
            Position {
                line: 1,
                character: 6
            }
        );
        assert_eq!(
            at(Encoding::Utf16),
            Position {
                line: 1,
                character: 3
            }
        );
        assert_eq!(
            at(Encoding::Utf32),
            Position {
                line: 1,
                character: 2
            }
        );
        for e in [Encoding::Utf8, Encoding::Utf16, Encoding::Utf32] {
            assert_eq!(&text[lines.offset(at(e), e)..], "x\n");
            assert_eq!(lines.at(lines.offset(at(e), e), e), at(e));
        }
        // Past the line's end is its end; past the text is its end.
        let far = Position {
            line: 0,
            character: 99,
        };
        assert_eq!(lines.offset(far, Encoding::Utf16), 2);
        let after = Position {
            line: 9,
            character: 0,
        };
        assert_eq!(lines.offset(after, Encoding::Utf16), text.len());
    }

    #[test]
    fn changes_splice_ranges_or_replace_the_document() {
        let mut doc = "red apple\n    ripe pear\n".to_owned();
        let r = |l1, c1, l2, c2| Range {
            start: Position {
                line: l1,
                character: c1,
            },
            end: Position {
                line: l2,
                character: c2,
            },
        };
        apply_change(&mut doc, Some(r(1, 4, 1, 8)), "sweet", Encoding::Utf16);
        assert_eq!(doc, "red apple\n    sweet pear\n");
        apply_change(&mut doc, Some(r(0, 4, 0, 9)), "plum", Encoding::Utf16);
        assert_eq!(doc, "red plum\n    sweet pear\n");
        apply_change(&mut doc, None, "new", Encoding::Utf16);
        assert_eq!(doc, "new");
    }
}

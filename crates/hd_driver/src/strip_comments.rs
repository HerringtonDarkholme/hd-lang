//! Comments removed from a source text, for browser std assets.
//!
//! Shared by `build.rs` (which embeds the result) and the tests (which prove
//! the result lexes like the original). A comment is what the lexer says is
//! one, so a `#` inside a string, a raw string or an interpolation stays.
//! Every line break stays, so line numbers and columns of code do not change,
//! but for a line that the browser build leaves out ([`NATIVE_LINE`]). The
//! native build keeps `##` doc comments, which `hd doc` reads; the browser
//! build drops them too.

use hd_diag::{Diagnostic, Severity};
use hd_syntax::{CommentKind, HeaderKind, HeaderSkeleton, Lexed, TokenBuf};

/// The comment that ends a line naming what the browser build leaves out, as
/// the line of `rt/mod.hd` that re-exports the checked runtime, whose files
/// the browser build drops. The whole line goes.
const NATIVE_LINE: &str = "# not in the browser build";

/// A range of the text to remove, and whether its line breaks stay.
struct Removed {
    start: usize,
    end: usize,
    breaks_stay: bool,
}

/// Browser std is a dependency of the playground package, so its own
/// `tests:` blocks never run (`module.test.integration.view`). Keep every
/// ordinary token and every newline; use the skeleton's spans, not text
/// matching. `lexed` and `skeleton` are `source`'s.
/// An error is one the lexer finds: what only the parser reports, std's
/// checks do.
/// cost: O(B + K log K) time and O(B) storage for B bytes and K tokens: one
/// search of the tokens per test block, and one of the lines per comment.
pub fn strip_browser_source(
    source: &str,
    lexed: &Lexed,
    skeleton: &HeaderSkeleton,
) -> Result<String, Vec<Diagnostic>> {
    let tokens = &lexed.tokens;
    let errors: Vec<_> = (lexed.diagnostics.iter())
        .filter(|d| d.severity == Severity::Error)
        .cloned()
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    // The skim's body runs on to the next line at the block's level, past the
    // comments and blank lines after the block, which stay: a test block ends
    // at its last token.
    let tests = (skeleton.bodies.iter())
        .filter(|body| body.kind == HeaderKind::Tests && body.header_indent == 0)
        .filter_map(|body| {
            let past = tokens.start.partition_point(|&at| at < body.body_end);
            let last = *tokens.end.get(past.checked_sub(1)?)?;
            Some(Removed {
                start: body.header_start as usize,
                end: last as usize,
                breaks_stay: true,
            })
        });
    let mut comments = comments(source, tokens).peekable();
    let mut tests = tests.peekable();
    // Both producers yield source order. Advance one producer on every step;
    // nested comments are skipped by strip_ranges once their test is removed.
    let ranges = std::iter::from_fn(move || match (comments.peek(), tests.peek()) {
        (Some(comment), Some(test)) if comment.start <= test.start => comments.next(),
        (_, Some(_)) => tests.next(),
        (Some(_), None) => comments.next(),
        (None, None) => None,
    });
    Ok(strip_ranges(source, ranges))
}

/// What goes with each comment: itself, or its whole line.
fn comments(source: &str, tokens: &TokenBuf) -> impl Iterator<Item = Removed> {
    (0..tokens.com_kind.len()).map(move |i| {
        let (start, end) = (tokens.com_start[i] as usize, tokens.com_end[i] as usize);
        let native = tokens.com_kind[i] == CommentKind::Plain
            && source[start..end].trim_end() == NATIVE_LINE;
        if !native {
            return Removed {
                start,
                end,
                breaks_stay: true,
            };
        }
        let line = tokens.line_of(tokens.com_start[i]);
        let after = tokens.line_start.get(line + 1);
        Removed {
            start: tokens.line_start[line] as usize,
            end: after.map_or(source.len(), |at| *at as usize),
            breaks_stay: false,
        }
    })
}

fn strip_ranges(source: &str, ranges: impl Iterator<Item = Removed>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    // cost: ordered ranges consume each source byte at most once. Removed
    // whitespace is trimmed once; covered ranges add no repeated byte scan.
    for removed in ranges {
        if removed.end <= at {
            continue;
        }
        let start = removed.start.max(at);
        out.push_str(&source[at..start]);
        let kept = out.trim_end_matches([' ', '\t']).len();
        out.truncate(kept);
        if removed.breaks_stay {
            let bytes = &source.as_bytes()[start..removed.end];
            out.extend(bytes.iter().filter(|&&byte| byte == b'\n').map(|_| '\n'));
        }
        at = removed.end;
    }
    out.push_str(&source[at..]);
    out
}

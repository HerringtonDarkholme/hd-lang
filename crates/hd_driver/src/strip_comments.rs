//! Comments removed from a source text, for browser std assets.
//!
//! Shared by `build.rs` (which embeds the result) and the tests (which prove
//! the result lexes like the original). A comment is found by the real lexer,
//! so a `#` inside a string, a raw string or an interpolation stays. Every
//! line break stays, so line numbers and columns of code do not change. The
//! native build keeps `##` doc comments, which `hd doc` reads; the browser
//! build drops them too.

use hd_diag::{Diagnostic, Severity};
use hd_syntax::{HeaderKind, TokenBuf, lex, skim_lexed};

/// Browser std is a dependency of the playground package, so its own
/// `tests:` blocks never run (`module.test.integration.view`). Keep every
/// ordinary token and every newline; use the skim's spans, not text matching.
/// An error is one the lexer finds: what only the parser reports, std's
/// checks do.
/// cost: O(B + K log K) time and O(B) storage for B bytes and K tokens: one
/// lexing, one skim, and one search of the tokens per test block.
pub fn strip_browser_source(source: &str) -> Result<String, Vec<Diagnostic>> {
    let lexed = lex(source.as_bytes());
    let skeleton = skim_lexed(source.as_bytes(), &lexed);
    let tokens = &lexed.tokens;
    let errors: Vec<_> = lexed
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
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
            Some((body.header_start as usize, last as usize))
        });
    let mut comments = comment_ranges(tokens).peekable();
    let mut tests = tests.peekable();
    // Both producers yield source order. Advance one producer on every step;
    // nested comments are skipped by strip_ranges once their test is removed.
    let ranges = std::iter::from_fn(move || match (comments.peek(), tests.peek()) {
        (Some(comment), Some(test)) if comment.0 <= test.0 => comments.next(),
        (_, Some(_)) => tests.next(),
        (Some(_), None) => comments.next(),
        (None, None) => None,
    });
    Ok(strip_ranges(source, ranges))
}

fn comment_ranges(tokens: &TokenBuf) -> impl Iterator<Item = (usize, usize)> + '_ {
    (0..tokens.com_kind.len()).map(|i| (tokens.com_start[i] as usize, tokens.com_end[i] as usize))
}

fn strip_ranges(source: &str, ranges: impl Iterator<Item = (usize, usize)>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    // cost: ordered ranges consume each source byte at most once. Removed
    // whitespace is trimmed once; covered ranges add no repeated byte scan.
    for (start, end) in ranges {
        if end <= at {
            continue;
        }
        let start = start.max(at);
        out.push_str(&source[at..start]);
        let kept = out.trim_end_matches([' ', '\t']).len();
        out.truncate(kept);
        out.extend(
            source.as_bytes()[start..end]
                .iter()
                .filter_map(|&byte| (byte == b'\n').then_some('\n')),
        );
        at = end;
    }
    out.push_str(&source[at..]);
    out
}

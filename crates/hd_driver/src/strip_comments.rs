//! Comments removed from a source text, for browser std assets.
//!
//! Shared by `build.rs` (which embeds the result) and the tests (which prove
//! the result lexes like the original). A comment is found by the real lexer,
//! so a `#` inside a string, a raw string or an interpolation stays. Every
//! line break stays, so line numbers and columns of code do not change. The
//! native build keeps `##` doc comments, which `hd doc` reads; the browser
//! build drops them too.

use hd_diag::{Diagnostic, Severity};
use hd_syntax::{SyntaxKind, TokenBuf, parse};

/// Browser std is a dependency of the playground package, so its own
/// `tests:` blocks never run (`module.test.integration.view`). Keep every
/// ordinary token and every newline; use parsed spans, not text matching.
/// cost: O(B+C+T) time, O(B) parser/output storage, constant iterator storage
/// for B bytes, C comments and T test blocks. No second lex or recursive walk.
pub fn strip_browser_source(source: &str) -> Result<String, Vec<Diagnostic>> {
    let parsed = parse(source.as_bytes());
    let errors: Vec<_> = parsed
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    let tokens = &parsed.tokens;
    let tests = parsed
        .tree
        .root()
        .children()
        .filter(|node| node.kind() == SyntaxKind::TestsBlock)
        .map(|node| {
            // ruled out: a diagnostic-free TestsBlock always contains its
            // keyword and a nonempty suite, so both token IDs are present.
            (
                tokens.start[node.first_token().idx()] as usize,
                tokens.end[node.last_token().idx()] as usize,
            )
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

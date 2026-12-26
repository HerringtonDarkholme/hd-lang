//! Stable virtual-std frame locations, shared by both CLI test targets.

/// Ignore only the line number of a `<std>/...hd:N` frame. User paths and
/// columns stay exact. Cost: one forward byte scan, fixed-size prefix checks,
/// and one output buffer; no scan restarts or input-controlled recursion.
pub(super) fn normalize_std_lines(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut normalized = String::with_capacity(text.len());
    let mut at = 0;
    let mut copied = 0;
    let mut frame = false;
    while at < bytes.len() {
        if !bytes[at].is_ascii() {
            let Some(character) = text[at..].chars().next() else {
                break;
            };
            frame &= !character.is_whitespace();
            at += character.len_utf8();
            continue;
        }
        if bytes[at..].starts_with(b"<std>/") {
            frame = true;
            at += b"<std>/".len();
            continue;
        }
        if frame && bytes[at..].starts_with(b".hd:") {
            let digits = at + b".hd:".len();
            let mut end = digits;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end != digits {
                normalized.push_str(&text[copied..digits]);
                normalized.push_str("LINE");
                copied = end;
            }
            frame = false;
            at = end;
            continue;
        }
        if bytes[at].is_ascii_whitespace() || matches!(bytes[at], b'"' | b'\'' | b'>' | b':') {
            frame = false;
        }
        at += 1;
    }
    normalized.push_str(&text[copied..]);
    normalized
}

#[cfg(test)]
mod tests {
    use super::normalize_std_lines;
    use std::fmt::Write as _;

    #[test]
    fn only_std_frame_lines_change_and_normalization_is_idempotent() {
        let text = "é <std>/testing.hd:1207 std.testing.assert\n    src/lib.hd:19 test name\n<std>/collections/list.hd:8:3 called\n<std>/num.hd:LINE unchanged\n<std>/missing\nsrc/lib.hd:44 stays\n";
        let expected = "é <std>/testing.hd:LINE std.testing.assert\n    src/lib.hd:19 test name\n<std>/collections/list.hd:LINE:3 called\n<std>/num.hd:LINE unchanged\n<std>/missing\nsrc/lib.hd:44 stays\n";
        assert_eq!(normalize_std_lines(text), expected);
        assert_eq!(normalize_std_lines(expected), expected);
        assert_eq!(
            normalize_std_lines("<std>/café.hd:9 é\n<std>/missing\u{a0}src/lib.hd:44"),
            "<std>/café.hd:LINE é\n<std>/missing\u{a0}src/lib.hd:44"
        );
        assert_eq!(
            normalize_std_lines("no frames src/lib.hd:7"),
            "no frames src/lib.hd:7"
        );
    }

    #[test]
    fn every_frame_in_a_stream_changes_without_losing_unchanged_prefixes() {
        let mut text = String::new();
        let mut expected = String::new();
        for line in 0..1000 {
            let _ = writeln!(
                text,
                "src/lib.hd:{line} <std>/testing.hd:{line} <std>/x.hd:LINE"
            );
            let _ = writeln!(
                expected,
                "src/lib.hd:{line} <std>/testing.hd:LINE <std>/x.hd:LINE"
            );
        }
        assert_eq!(normalize_std_lines(&text), expected);
        assert_eq!(
            normalize_std_lines("<std>/x.hd:7<std>/y.hd:99"),
            "<std>/x.hd:LINE<std>/y.hd:LINE"
        );
    }
}

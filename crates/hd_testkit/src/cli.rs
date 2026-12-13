//! CLI fixture command-line support.

/// Split a fixture command into POSIX shell words without running a shell.
///
/// Quotes and backslashes follow `shlex`; malformed quoting is rejected.
/// Cost: O(input bytes) time and storage. The existing shlex state machine
/// scans forward without retries or input-controlled native recursion.
pub fn words(command: &str) -> Result<Vec<String>, &'static str> {
    shlex::split(command).ok_or("unterminated quote or trailing backslash")
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_words_preserve_quoted_and_escaped_arguments() {
        let cases: &[(&str, &[&str])] = &[
            ("", &[]),
            ("hd test", &["hd", "test"]),
            ("hd\ttest  file.hd", &["hd", "test", "file.hd"]),
            (
                "hd test --filter 'equal with reason'",
                &["hd", "test", "--filter", "equal with reason"],
            ),
            (
                r#"hd "equal with reason" escaped\ space "" '' ab"cd"'ef' λ"#,
                &[
                    "hd",
                    "equal with reason",
                    "escaped space",
                    "",
                    "",
                    "abcdef",
                    "λ",
                ],
            ),
            (
                r#"hd 'a\b' "a\q" "a\"b" "a\\b""#,
                &["hd", r"a\b", r"a\q", "a\"b", r"a\b"],
            ),
            (
                r"hd '$HOME' '*' ';' a#b # comment",
                &["hd", "$HOME", "*", ";", "a#b"],
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(
                super::words(input).expect("valid words"),
                *expected,
                "{input}"
            );
        }
        for input in ["hd 'unfinished", "hd \"unfinished", "hd unfinished\\"] {
            assert!(super::words(input).is_err(), "{input}");
        }
    }
}

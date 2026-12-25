//! What a file's skeleton says of it, as the syntax stage computes it.

use hd_syntax::HeaderSkeleton;

fn skim(text: &str) -> HeaderSkeleton {
    hd_testkit::syntax(text).skeleton
}

/// The hashes that key cached diagnostics see the line-ending form
/// (#1862): a fix-it holds the file's ending and byte offsets.
#[test]
fn keyed_hashes_follow_the_line_endings() {
    let lf = include_str!("skim/use_and_function.hd");
    let crlf = lf.replace('\n', "\r\n");
    let one = lf.replacen('\n', "\r\n", 1);
    let (a, b, c) = (skim(lf), skim(&crlf), skim(&one));
    for (x, y) in [(&a, &b), (&a, &c), (&b, &c)] {
        assert_ne!(x.token_hash, y.token_hash);
        assert_ne!(x.api_text_hash, y.api_text_hash);
        assert_ne!(x.template_text_hash, y.template_text_hash);
    }
    // A plain comment edit still keeps them, in a CRLF file too.
    let edited = skim(&crlf.replace("# x", "# y"));
    assert_eq!(edited.token_hash, b.token_hash);
    assert_eq!(edited.api_text_hash, b.api_text_hash);
}

#[test]
fn token_hash_ignores_plain_comments_only() {
    let base = include_str!("skim/body.hd");
    let hash = |s: &str| skim(s).token_hash;
    // The same body with a leading, a trailing and an own-line comment
    // and a blank line.
    let commented = include_str!("skim/body_commented.hd");
    assert_eq!(hash(base), hash(commented));
    // Its code lines are the lines of `base`, by their starts.
    let starts: Vec<u32> = base
        .lines()
        .map(|line| {
            let at = commented.find(line).expect("a line of the body");
            u32::try_from(at).expect("a small file")
        })
        .collect();
    assert_eq!(skim(commented).code_lines, starts);
    for changed in [
        base.replace("x := 1", "x := 2"),
        base.replace("x := 1", "x :=  1"),
        base.replace("    return", "\treturn"),
        format!("## doc\n{base}"),
    ] {
        assert_ne!(hash(base), hash(&changed), "{changed:?}");
    }
}

#[test]
fn api_hash_leaves_out_top_level_statements_and_bracketed_breaks() {
    let hash = |s: &str| skim(s).api_text_hash;
    let base = include_str!("skim/api.hd");
    for same in [
        // A top-level statement edited, or removed and one added.
        base.replace("limit := 10", "limit := 11")
            .replace("limit > 3", "limit > 4")
            .replace("\"big\"", "\"bigger\""),
        include_str!("skim/api_statement_after.hd").to_owned(),
        // A line break inside a header's brackets.
        base.replace("(a: i32, b: i32)", "(\n    a: i32,\n    b: i32\n)"),
    ] {
        assert_ne!(base, same);
        assert_eq!(hash(base), hash(&same), "{same:?}");
    }
    for changed in [
        base.replace("std.io", "std.fs"),
        base.replace("b: i32", "b: i64"),
    ] {
        assert_ne!(hash(base), hash(&changed), "{changed:?}");
    }
}

#[test]
fn api_hash_includes_kept_layout() {
    let first = include_str!("skim/by_structure.hd");
    // The last line indented into the `if` suite.
    let second = first.replace("\n    other", "\n        other");
    assert_ne!(first, second);
    assert_ne!(skim(first).api_text_hash, skim(&second).api_text_hash);
}

#[test]
fn template_hash_keeps_bodies_whose_signature_is_inferred() {
    let base = include_str!("skim/template_bodies.hd");
    let hash = |s: &str| skim(s).template_text_hash;
    let api = |s: &str| skim(s).api_text_hash;
    for (from, to, kept) in [
        ("    1\n", "    10\n", true),
        ("    3\n", "    30\n", true),
        ("    2\n", "    20\n", false),
        ("    4\n", "    40\n", false),
        ("\"5\"", "\"50\"", false),
        ("        6\n", "        60\n", false),
    ] {
        let edited = base.replace(from, to);
        assert_ne!(base, edited, "{from:?}");
        assert_eq!(api(base), api(&edited), "{from:?}");
        assert_eq!(hash(base) == hash(&edited), kept, "{from:?}");
    }
}

/// Only `use` lines are uses (#1881), placed by the `tests:` blocks:
/// each form of line that starts with a name, a group continued to
/// its `}` on later lines, and a `use` inside a multiline string, in
/// LF and CRLF text.
#[test]
fn uses_are_the_use_lines_placed_by_the_tests_blocks() {
    let lf = include_str!("skim/uses.hd");
    for (text, nl) in [(lf.to_owned(), "\n"), (lf.replace('\n', "\r\n"), "\r\n")] {
        let sk = skim(&text);
        let lines = |ranges: &[(u32, u32)]| -> Vec<String> {
            ranges
                .iter()
                .map(|&(lo, hi)| text[lo as usize..hi as usize].to_owned())
                .collect()
        };
        assert_eq!(
            lines(&sk.uses),
            [
                "use std.a",
                "use std.b.{c}",
                &format!("use std.g.{{{nl}    h,{nl}    i,{nl}}}"),
                "use self.d as e",
                "use std.after"
            ]
        );
        assert_eq!(lines(&sk.test_uses), ["use pkg.t", "use std.u.{v}"]);
    }
}

/// A function body in a `by` implementation stays in the template
/// hash however the implementations nest and order: before, inside,
/// between and after them.
#[test]
fn template_hash_keeps_each_body_of_a_by_implementation() {
    let base = include_str!("skim/by_bodies.hd");
    let hash = |s: &str| skim(s).template_text_hash;
    for (body, kept) in [
        ("1", true),
        ("2", false),
        ("3", true),
        ("4", true),
        ("5", false),
        ("6", false),
        ("7", true),
    ] {
        let edited = base.replace(&format!("{body}\n"), &format!("{body}0\n"));
        assert_ne!(base, edited, "body {body}");
        assert_eq!(hash(base) == hash(&edited), kept, "body {body}");
    }
}

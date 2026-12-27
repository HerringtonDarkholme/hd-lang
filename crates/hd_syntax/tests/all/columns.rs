//! A build keeps a file's syntax as the bytes that a stage gave, and a tool
//! reads them; columns that make none are refused (`hd_syntax::columns`).

use hd_syntax::columns::{Column, Columns, Tag};
use hd_testkit::{lex, parse};

/// The syntax stage lexes too: its tokens are those of the lexing stage.
#[test]
fn the_parsers_tokens_are_the_lexers() {
    for text in [
        "",
        "## Module doc.\n\n# plain\nstruct P:\n    x: i32 # tail\n\n\tfn broken(:\n",
        "fn f(\nfn g() -> i32: 1\n'unterminated \"string\n",
        include_str!("../../../../lib/std/iter.hd"),
    ] {
        let lexed = lex(text.as_bytes());
        let parsed = parse(text.as_bytes());
        assert_eq!(parsed.tokens.kind, lexed.tokens.kind);
        assert_eq!(parsed.tokens.start, lexed.tokens.start);
        assert_eq!(parsed.tokens.end, lexed.tokens.end);
    }
}

#[test]
fn bad_columns_are_refused_with_their_reason() {
    let mut columns = Columns::new(b"abc");
    let mut refuse = |tag: Tag, values: Column<'_>, why: &str| {
        let error = columns.put(tag, values).unwrap_err();
        assert!(error.0.contains(why), "{error} lacks {why}");
    };
    refuse(Tag::TokStart, Column::Bytes(&[0]), "of 1-byte elements");
    refuse(Tag::TokStart, Column::Words(&[0]), "TokStart as column 1");
    let mut columns = Columns::new(b"abc");
    columns.put(Tag::TokKind, Column::Bytes(&[250])).unwrap();
    let error = columns.file().unwrap_err();
    assert!(error.0.contains("not 21"), "{error}");
}

#[test]
fn no_column_declines() {
    assert!(Columns::new(b"abc").file().unwrap().is_none());
}

#[test]
fn tags_are_numbered_from_one() {
    assert_eq!(Tag::of(1), Some(Tag::TokKind));
    assert_eq!(Tag::of(21), Some(Tag::Skim));
    assert_eq!(Tag::of(0), None);
    assert_eq!(Tag::of(22), None);
}

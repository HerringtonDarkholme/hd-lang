//! Source queries remain usable at empty, truncated and non-UTF-8 boundaries.

use hd_syntax::GreenTree;
use hd_testkit::lex;
use hd_testkit::parse;

#[test]
fn a_default_tree_is_empty_but_an_empty_source_has_a_root() {
    let tree = GreenTree::default();
    assert!(tree.is_empty());
    assert_eq!(tree.len(), 0);
    let parsed = parse(b"");
    assert!(!parsed.tree.is_empty());
    assert_eq!(parsed.tree.len(), 1);
    assert_eq!(parsed.tree.root().children().count(), 0);
    assert_eq!(parsed.tree.root().direct_tokens().count(), 0);
    assert_eq!(parsed.tree.parent(parsed.tree.root().index()), None);
}

#[test]
fn text_that_is_not_utf8_has_no_tokens_and_one_error() {
    for source in [
        b"\xff".as_slice(),
        b"fn good() -> void: pass\n\xff",
        b"\xf0\x9f",
    ] {
        let lexed = lex(source);
        assert!(lexed.tokens.is_empty());
        let codes: Vec<_> = lexed.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [hd_diag::Code::InvalidToken]);
    }
}

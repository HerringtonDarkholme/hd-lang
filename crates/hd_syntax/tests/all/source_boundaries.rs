//! Source queries remain usable at empty, truncated and non-UTF-8 boundaries.

use hd_base::{Hash128, TokenIdx};
use hd_syntax::{GreenTree, doc_text, skim, top_level_names};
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
fn absent_declaration_tokens_have_no_documentation() {
    for source in [
        "",
        "## Module only.\n\n",
        include_str!("documented_item.hd"),
    ] {
        let lexed = lex(source.as_bytes());
        assert_eq!(
            doc_text(source, &lexed.tokens, TokenIdx::from_raw(u32::MAX - 1)),
            ""
        );
    }
}

#[test]
fn invalid_utf8_skim_has_no_reusable_skeleton() {
    for source in [
        b"\xff".as_slice(),
        b"fn good() -> void: pass\n\xff",
        b"\xf0\x9f",
    ] {
        let skeleton = skim(source);
        assert!(skeleton.broken);
        assert_eq!(skeleton.bodies, [] as [hd_syntax::BodyRange; 0]);
        assert_eq!(skeleton.uses, [] as [(u32, u32); 0]);
        assert_eq!(skeleton.test_uses, [] as [(u32, u32); 0]);
        assert_eq!(skeleton.code_lines, [] as [u32; 0]);
        assert_eq!(skeleton.source_hash, Hash128::default());
        assert_eq!(skeleton.api_text_hash, Hash128::default());
        assert_eq!(skeleton.template_text_hash, Hash128::default());
        assert_eq!(skeleton.token_hash, Hash128::default());
    }
}

#[test]
fn an_unfinished_annotation_does_not_invent_a_declaration_name() {
    hd_testkit::install_parser();
    for tail in ["@derive(", "@derive(Eq", "@derive((Eq)"] {
        let source = format!("fn earlier() -> void: pass\n{tail}");
        assert_eq!(top_level_names(&source), ["earlier"]);
    }
    assert_eq!(
        top_level_names("@derive(Eq) pub struct Kept: pass\n"),
        ["Kept"]
    );
}

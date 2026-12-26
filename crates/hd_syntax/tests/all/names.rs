//! The names a file declares, from its tokens alone.

use hd_syntax::{function_names, top_level_names, top_level_names_from_tokens};

#[test]
fn a_method_name_is_a_function_name_but_not_a_top_level_one() {
    let text = include_str!("names_declared.hd");
    let tokens = hd_testkit::lex(text.as_bytes()).tokens;
    assert_eq!(
        top_level_names_from_tokens(text, &tokens),
        ["most", "Shape", "bonus", "rate"]
    );
    assert_eq!(function_names(text, &tokens), ["area", "bonus"]);
}

#[test]
fn an_unfinished_annotation_does_not_invent_a_declaration_name() {
    hd_testkit::install_parser();
    let text = include_str!("names_annotated.hd");
    assert_eq!(top_level_names(text), ["earlier", "Kept"]);
    let at = text.find("@derive").expect("the annotation");
    for tail in ["@derive(", "@derive(Eq"] {
        assert_eq!(top_level_names(&text[..at + tail.len()]), ["earlier"]);
    }
}

//! The names a file declares, from its tokens alone.

use hd_syntax::{function_names, top_level_names_from_tokens};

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

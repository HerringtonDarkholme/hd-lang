//! The editor's hover and completion over a session's files.

use hd_web::{STATUS_OK, Session};

use crate::lsp_at;

const MAIN: &str = include_str!("inputs/lsp_hover.hd");
const LIB: &str = include_str!("inputs/lsp_lib.hd");
const SHAPES: &str = include_str!("inputs/lsp_shapes.hd");
const MEMBER: &str = include_str!("inputs/lsp_member.hd");

fn session() -> Session {
    Session::new(crate::std_fixture::std().clone())
}

#[test]
fn hover_in_the_playground_shows_a_functions_signature_and_doc() {
    let mut s = session();
    let r = s.respond(&lsp_at(&[("src/main.hd", MAIN)], "src/main.hd", 8, 5, 12));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    assert!(r.json.contains("fn area(side: i64) -> i64"), "{}", r.json);
    assert!(r.json.contains("The area of a square."), "{}", r.json);
    let none = s.respond(&lsp_at(&[("src/main.hd", MAIN)], "src/main.hd", 8, 3, 0));
    assert_eq!(
        (none.status, none.json.as_str()),
        (STATUS_OK, "{\"hover\":null}")
    );
    let renamed = MAIN.replace("area", "surface");
    let r2 = s.respond(&lsp_at(
        &[("src/main.hd", &renamed)],
        "src/main.hd",
        8,
        5,
        12,
    ));
    assert_eq!(r2.status, STATUS_OK, "{}", r2.json);
    assert!(
        r2.json.contains("fn surface(side: i64) -> i64"),
        "{}",
        r2.json
    );
}

#[test]
fn a_hover_reads_the_other_files_as_given_not_as_last_hovered() {
    let mut s = session();
    let files = [("src/lib.hd", LIB), ("src/shapes.hd", SHAPES)];
    let shown = s.respond(&lsp_at(&files, "src/lib.hd", 8, 4, 12));
    assert_eq!(shown.status, STATUS_OK, "{}", shown.json);
    assert!(
        shown.json.contains("The area of a square."),
        "{}",
        shown.json
    );
    let _ = s.respond(&lsp_at(&files, "src/shapes.hd", 8, 1, 8));
    let updated = SHAPES.replace("The area of a square.", "Side times side.");
    let files2 = [("src/lib.hd", LIB), ("src/shapes.hd", updated.as_str())];
    let shown2 = s.respond(&lsp_at(&files2, "src/lib.hd", 8, 4, 12));
    assert_eq!(shown2.status, STATUS_OK, "{}", shown2.json);
    assert!(shown2.json.contains("Side times side."), "{}", shown2.json);
}

#[test]
fn completion_in_the_playground_offers_a_receivers_members() {
    let mut s = session();
    let r = s.respond(&lsp_at(
        &[("src/main.hd", MEMBER)],
        "src/main.hd",
        9,
        10,
        14,
    ));
    assert_eq!(r.status, STATUS_OK, "{}", r.json);
    // A struct of `Copy` members has `clone` (`ref.clone.auto`).
    assert_eq!(
        r.json,
        "{\"completion\":[{\"label\":\"clone\",\"kind\":\"method\",\"detail\":null,\"key\":[1,0]},{\"label\":\"twice\",\"kind\":\"method\",\"detail\":null,\"key\":[1,1]},{\"label\":\"x\",\"kind\":\"field\",\"detail\":\"i64\",\"key\":[1,2]}]}"
    );
}

//! The editor's hover and completion over a session's files.

use hd_web::Session;
use hd_web::lsp::Place;

const MAIN: &str = include_str!("inputs/lsp_hover.hd");
const LIB: &str = include_str!("inputs/lsp_lib.hd");
const SHAPES: &str = include_str!("inputs/lsp_shapes.hd");

/// A session with a Node process in place of the page that runs the editor's
/// stage.
fn session() -> Session {
    hd_web::stage::edit_with(hd_stages::testing::editor);
    Session::new(crate::std_fixture::std().clone())
}

fn at(file: &str, line: u32, character: u32) -> Place<'_> {
    Place {
        file,
        line,
        character,
    }
}

fn files(text: &str) -> Vec<(String, String)> {
    vec![("src/main.hd".to_owned(), text.to_owned())]
}

#[test]
fn hover_in_the_playground_shows_a_functions_signature_and_doc() {
    let mut s = session();
    // `area` in `println(area(3)...)`.
    let shown = s
        .hover(&files(MAIN), at("src/main.hd", 5, 12))
        .expect("the project loads")
        .expect("a hover");
    assert!(shown.contains("fn area(side: i64) -> i64"), "{shown}");
    assert!(shown.contains("The area of a square."), "{shown}");
    // A position at no name.
    assert_eq!(s.hover(&files(MAIN), at("src/main.hd", 3, 0)), Ok(None));
    // Each hover reads the files it is given: an edit is never out of date.
    let renamed = MAIN.replace("area", "surface");
    let shown = s
        .hover(&files(&renamed), at("src/main.hd", 5, 12))
        .expect("the project loads")
        .expect("a hover");
    assert!(shown.contains("fn surface(side: i64) -> i64"), "{shown}");
}

#[test]
fn a_hover_reads_the_other_files_as_given_not_as_last_hovered() {
    let mut s = session();
    let mut files = vec![
        ("src/lib.hd".to_owned(), LIB.to_owned()),
        ("src/shapes.hd".to_owned(), SHAPES.to_owned()),
    ];
    // `area` in `shapes.area(twice)`.
    let area = at("src/lib.hd", 4, 12);
    let shown = s.hover(&files, area).unwrap().expect("a hover");
    assert!(shown.contains("The area of a square."), "{shown}");
    // Hovering `shapes.hd` opens it; its edit after must still reach
    // `lib.hd`'s next hover.
    s.hover(&files, at("src/shapes.hd", 1, 8)).unwrap();
    files[1].1 = SHAPES.replace("The area of a square.", "Side times side.");
    let shown = s.hover(&files, area).unwrap().expect("a hover");
    assert!(shown.contains("Side times side."), "{shown}");
}

const MEMBER: &str = include_str!("inputs/lsp_member.hd");

#[test]
fn completion_in_the_playground_offers_a_receivers_members() {
    let mut s = session();
    let files = vec![("src/main.hd".to_owned(), MEMBER.to_owned())];
    // After `p.` in `println(p.)`.
    let items = s
        .complete(&files, at("src/main.hd", 10, 14))
        .expect("loads");
    let shown: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|i| (i.label.as_str(), i.detail.as_deref()))
        .collect();
    // A struct of `Copy` members has `clone` (`ref.clone.auto`).
    let members = [("clone", None), ("twice", None), ("x", Some("i64"))];
    assert_eq!(shown, members);
}

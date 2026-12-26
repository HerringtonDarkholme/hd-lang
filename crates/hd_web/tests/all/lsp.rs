//! The editor's hover over a session's files: `hd lsp`'s server in the
//! compiler, asked what a name refers to.

use hd_web::Session;

const MAIN: &str = include_str!("inputs/lsp_hover.hd");
const LIB: &str = include_str!("inputs/lsp_lib.hd");
const SHAPES: &str = include_str!("inputs/lsp_shapes.hd");

/// A session with a Node process in place of the page that runs its
/// documentation's stage.
fn session() -> Session {
    hd_web::stage::document_with(hd_stages::testing::documentation);
    Session::new(crate::std_fixture::std().clone())
}

fn files(text: &str) -> Vec<(String, String)> {
    vec![("src/main.hd".to_owned(), text.to_owned())]
}

#[test]
fn hover_in_the_playground_shows_a_functions_signature_and_doc() {
    let mut s = session();
    // `area` in `println(area(3)...)`.
    let shown = s
        .hover(&files(MAIN), "src/main.hd", (5, 12))
        .expect("the project loads")
        .expect("a hover");
    assert!(shown.contains("fn area(side: i64) -> i64"), "{shown}");
    assert!(shown.contains("The area of a square."), "{shown}");
    // A position at no name.
    assert_eq!(s.hover(&files(MAIN), "src/main.hd", (3, 0)), Ok(None));
    // Each hover reads the files it is given: an edit is never out of date.
    let renamed = MAIN.replace("area", "surface");
    let shown = s
        .hover(&files(&renamed), "src/main.hd", (5, 12))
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
    let area = (4, 12);
    let shown = s
        .hover(&files, "src/lib.hd", area)
        .unwrap()
        .expect("a hover");
    assert!(shown.contains("The area of a square."), "{shown}");
    // Hovering `shapes.hd` opens it; its edit after must still reach
    // `lib.hd`'s next hover.
    s.hover(&files, "src/shapes.hd", (1, 8)).unwrap();
    files[1].1 = SHAPES.replace("The area of a square.", "Side times side.");
    let shown = s
        .hover(&files, "src/lib.hd", area)
        .unwrap()
        .expect("a hover");
    assert!(shown.contains("Side times side."), "{shown}");
}

const MEMBER: &str = include_str!("inputs/lsp_member.hd");

#[test]
fn completion_in_the_playground_offers_a_receivers_members() {
    let mut s = session();
    let files = vec![("src/main.hd".to_owned(), MEMBER.to_owned())];
    // After `p.` in `println(p.)`.
    let items = s.complete(&files, "src/main.hd", (10, 14)).expect("loads");
    let shown: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|i| (i.item.label.as_str(), i.item.detail.as_deref()))
        .collect();
    // A struct of `Copy` members has `clone` (`ref.clone.auto`).
    assert_eq!(
        shown,
        [("clone", None), ("twice", None), ("x", Some("i64"))]
    );
}

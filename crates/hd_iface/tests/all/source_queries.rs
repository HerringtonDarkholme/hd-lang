//! Read-only source and declaration queries used by diagnostics and tooling.

use hd_base::{FileId, TokenIdx};
use hd_iface::Src;
use hd_testkit::parse;

#[test]
fn empty_source_queries_keep_the_file_and_have_empty_ranges() {
    let parsed = parse(b"");
    let src = Src {
        parse: &parsed,
        text: "",
        file: FileId::from_raw(7),
    };
    let root = src.root();
    assert_eq!(src.span(root).file, src.file);
    assert_eq!((src.span(root).lo, src.span(root).hi), (0, 0));
    for token in [TokenIdx::NONE, TokenIdx::from_raw(0)] {
        assert_eq!(src.tkind(token), None);
        assert_eq!(src.text(token), "");
    }
}

#[test]
fn declarations_answer_their_name() {
    let text = "pub fn sample() -> i32:\n    +1\n\ntype Number = i32\n";
    let parsed = parse(text.as_bytes());
    assert!(parsed.is_ok(), "{:?}", parsed.diagnostics);
    let src = Src {
        parse: &parsed,
        text,
        file: FileId::from_raw(2),
    };
    assert_eq!(
        src.declarations().map(|(name, _)| name).collect::<Vec<_>>(),
        ["sample", "Number"]
    );
}

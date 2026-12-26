//! `Ask::Annotate` (#3318): what every identifier of the queried modules
//! refers to, which `hd doc` prebuilds for its examples. A local's borrow
//! source is given only where the checker establishes exactly one.

use hd_driver::ide::{Annotated, Ask, Kind, Query, TokenFact};
use hd_driver::{Goal, Packages, build_packages};
use hd_project::MemorySources;

const MAIN: &str = include_str!("annotate.hd");

fn annotate() -> Annotated {
    let mut src = MemorySources::default();
    src.insert("main.hd", MAIN);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&src, &store);
    let packages = Packages {
        query: Some(Query {
            file: "main".to_owned(),
            offset: 0,
            ask: Ask::Annotate,
        }),
        ..Packages::default()
    };
    let out = build_packages(&host, "app", &packages, &Goal::CheckTests);
    assert!(!out.diags.has_errors(), "{}", out.render());
    let mut all = out.annotations.expect("an annotate query is answered");
    assert_eq!(all.len(), 1, "one module starts with `main`");
    all.pop().expect("one")
}

/// The facts of the `n`th identifier `name` in the text.
fn fact<'a>(a: &'a Annotated, name: &str, n: usize) -> &'a TokenFact {
    let at = MAIN
        .match_indices(name)
        .filter(|&(i, _)| {
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            !word(MAIN[..i].chars().next_back()) && !word(MAIN[i + name.len()..].chars().next())
        })
        .nth(n)
        .map(|(i, _)| u32::try_from(i).expect("small"))
        .expect("the name occurs");
    a.tokens
        .iter()
        .find(|t| t.span.0 == at)
        .unwrap_or_else(|| panic!("no fact for {name} #{n}: {:#?}", a.tokens))
}

fn text((lo, hi): (u32, u32)) -> &'static str {
    &MAIN[lo as usize..hi as usize]
}

#[test]
fn locals_carry_their_type_and_binding() {
    let a = annotate();
    let first = fact(&a, "first", 0);
    let first_use = fact(&a, "first", 1);
    assert_eq!(first.kind, Kind::Local);
    assert_eq!(
        first.binding,
        Some(first.span),
        "a declaration binds itself"
    );
    assert_eq!(first_use.binding, first.binding, "a use names its binding");
    assert_eq!(first.ty.as_deref(), Some("&i32?"));
}

#[test]
fn items_and_methods_name_their_declaration() {
    let a = annotate();
    let method = fact(&a, "first_ref", 2);
    assert_eq!(method.kind, Kind::Method);
    assert_eq!(
        method.item.as_ref().map(|(_, n)| n.as_str()),
        Some("Path.first_ref")
    );
    let ty = fact(&a, "Path", 2);
    assert_eq!(ty.kind, Kind::Item);
    let size = fact(&a, "size", 2);
    assert_eq!(size.kind, Kind::Method);
    assert_eq!(
        size.item.as_ref().map(|(_, n)| n.as_str()),
        Some("Size.size"),
        "a trait method under its trait"
    );
}

#[test]
fn a_field_and_a_label_name_the_field() {
    let a = annotate();
    // In `self.points.first_ref()` and in `Path { points: [1, 2] }`.
    for n in [1, 3] {
        let points = fact(&a, "points", n);
        assert_eq!(points.kind, Kind::Field, "{n}");
        assert_eq!(
            points.item.as_ref().map(|(_, n)| n.as_str()),
            Some("Path.points"),
            "{n}"
        );
    }
}

#[test]
fn an_established_borrow_names_its_source() {
    let a = annotate();
    let first = fact(&a, "first", 0);
    assert_eq!(first.borrows.map(text), Some("path"), "the receiver");
    let whole = fact(&a, "whole", 0);
    assert_eq!(whole.borrows.map(text), Some("path"), "`&path`");
}

#[test]
fn an_unknown_borrow_source_gives_no_field() {
    let a = annotate();
    let larger = fact(&a, "larger", 0);
    assert_eq!(larger.kind, Kind::Local);
    assert_eq!(larger.borrows, None, "two arguments share the origin");
    assert_eq!(fact(&a, "x", 0).borrows, None, "a value borrows nothing");
}

#[test]
fn a_mutable_local_binds_at_its_name() {
    let a = annotate();
    let held = fact(&a, "held", 0);
    assert_eq!(held.binding, Some(held.span), "`mut` is not the name");
    assert_eq!(fact(&a, "held", 1).binding, held.binding);
    assert_eq!(held.borrows.map(text), Some("path"), "`&path`");
}

//! The documentation of a module and of its items.

use hd_syntax::{Decl, NodeRef, SyntaxKind, doc_text, module_doc_text};
use hd_testkit::parse;

#[test]
fn documentation_keeps_markdown_hard_break_spaces() -> Result<(), &'static str> {
    let source = include_str!("docs_hard_break.hd");
    let parsed = parse(source.as_bytes());
    let declaration = parsed
        .tree
        .root()
        .children()
        .find_map(Decl::cast)
        .ok_or("missing declaration")?;
    assert_eq!(
        doc_text(source, &parsed.tokens, declaration.node().first_token()),
        "First line.  \nSecond line."
    );
    Ok(())
}

#[test]
fn a_distant_doc_does_not_attach_across_many_declarations() {
    use std::fmt::Write;
    let mut src = String::from("## First declaration.\nfn first() -> i32: 1\n");
    for index in 0..10_000 {
        writeln!(src, "fn item_{index}() -> i32: 1").unwrap();
    }
    let parsed = parse(src.as_bytes());
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let declarations: Vec<_> = parsed
        .tree
        .root()
        .children()
        .filter_map(Decl::cast)
        .collect();
    assert_eq!(declarations.len(), 10_001);
    for (index, declaration) in declarations.iter().enumerate() {
        assert_eq!(
            doc_text(&src, &parsed.tokens, declaration.node().first_token()),
            if index == 0 { "First declaration." } else { "" }
        );
    }
}

#[test]
fn item_and_module_text() {
    let src = include_str!("docs_item_and_module.hd");
    let p = parse(src.as_bytes());
    assert_eq!(module_doc_text(src, &p.tokens), "The module.\nSecond line.");
    let docs: Vec<String> = p
        .tree
        .root()
        .children()
        .filter_map(Decl::cast)
        .map(|d| doc_text(src, &p.tokens, d.node().first_token()))
        .collect();
    assert_eq!(docs, ["Adds one.\n\n   indented", ""]);
}

/// `grammar.annot.module-line`: a first-line `@deprecated` is the
/// module's, under the root, and the module doc still follows it
/// (`lex.doc.module.v2`). Any other first-line decorator is its
/// declaration's.
#[test]
fn a_module_mark_precedes_the_module_doc() {
    let src = include_str!("docs_module_mark.hd");
    let p = parse(src.as_bytes());
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert_eq!(module_doc_text(src, &p.tokens), "The module.");
    let top: Vec<_> = p.tree.root().children().collect();
    assert_eq!(top[0].kind(), SyntaxKind::Decorator);
    let decorated = |n: &NodeRef<'_>| n.children().any(|c| c.kind() == SyntaxKind::Decorator);
    let decls: Vec<_> = top.iter().filter_map(|n| Decl::cast(*n)).collect();
    assert_eq!(decls.len(), 2);
    assert!(!decorated(&decls[0].node()) && decorated(&decls[1].node()));
    assert_eq!(
        doc_text(src, &p.tokens, decls[0].node().first_token()),
        "Adds one."
    );

    let src = include_str!("docs_first_line_decorator.hd");
    let p = parse(src.as_bytes());
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert_eq!(p.tokens.module_mark(src), 0);
    let decl = p
        .tree
        .root()
        .children()
        .find_map(Decl::cast)
        .map(Decl::node);
    assert!(decl.is_some_and(|d| decorated(&d)));
}

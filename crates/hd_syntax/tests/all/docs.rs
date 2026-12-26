//! The documentation of a module beside its mark.

use hd_syntax::{CommentKind, Decl, NodeRef, SyntaxKind};
use hd_testkit::parse;

/// `grammar.annot.module-line`: a first-line `@deprecated` is the
/// module's, under the root, and the module doc still follows it
/// (`lex.doc.module.v2`). Any other first-line decorator is its
/// declaration's.
#[test]
fn a_module_mark_precedes_the_module_doc() {
    let src = include_str!("docs_module_mark.hd");
    let p = parse(src.as_bytes());
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert_eq!(
        p.tokens.com_kind,
        [CommentKind::ModuleDoc, CommentKind::Doc]
    );
    let top: Vec<_> = p.tree.root().children().collect();
    assert_eq!(top[0].kind(), SyntaxKind::Decorator);
    let decorated = |n: &NodeRef<'_>| n.children().any(|c| c.kind() == SyntaxKind::Decorator);
    let decls: Vec<_> = top.iter().filter_map(|n| Decl::cast(*n)).collect();
    assert_eq!(decls.len(), 2);
    assert!(!decorated(&decls[0].node()) && decorated(&decls[1].node()));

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

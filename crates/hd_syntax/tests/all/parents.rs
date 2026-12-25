//! `GreenTree::parent`: each node's parent from links built once, the
//! root's none.

use hd_testkit::parse;

#[test]
fn a_declarations_body_is_its_block_child() {
    let parsed = parse(include_bytes!("parents.hd"));
    let tree = &parsed.tree;
    let mut bodies = 0;
    for node in tree.root().descendants() {
        if let Some(body) = hd_syntax::Decl::cast(node).and_then(hd_syntax::Decl::body) {
            assert_eq!(body.kind(), hd_syntax::SyntaxKind::Block);
            assert_eq!(tree.parent(body.index()), Some(node.index()));
            bodies += 1;
        }
    }
    assert!(bodies > 0);
}

#[test]
fn each_node_walks_up_to_the_root_through_its_parent() {
    let parsed = parse(include_bytes!("parents.hd"));
    let tree = &parsed.tree;
    let root = tree.root().index();
    assert_eq!(tree.parent(root), None);
    for node in tree.root().descendants() {
        let up = tree
            .parent(node.index())
            .expect("a node below the root has a parent");
        // The parent holds the node, and the node is one of its children.
        let parent = tree.node(up);
        assert!(
            parent.index().raw() < node.index().raw() && node.end().raw() <= parent.end().raw()
        );
        assert!(parent.children().any(|c| c.index() == node.index()));
        // The walk up ends at the root.
        let mut at = node.index();
        while let Some(next) = tree.parent(at) {
            at = next;
        }
        assert_eq!(at, root);
    }
}

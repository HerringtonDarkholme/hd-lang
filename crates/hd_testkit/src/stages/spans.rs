//! Where the instructions of a build's bodies stand in one of its files.

use hd_base::{HashMap, NodeIdx};
use hd_syntax::{Parse, SyntaxKind};
use std::sync::Arc;

/// The bodies of the module that is a file.
pub struct Spans {
    /// How the paths of the module's items start, its text and its syntax;
    /// `None` when the build has no such file.
    module: Option<(String, Arc<str>, Parse)>,
    /// By a body's path, the syntax node of each of its instructions.
    nodes: HashMap<String, Vec<NodeIdx>>,
}

impl Spans {
    /// Those of the file `file` in the build `built`.
    #[must_use]
    pub fn of(built: &hd_driver::Output, file: &str) -> Self {
        let m = built.files.iter().position(|f| f == file);
        let module = m.and_then(|m| {
            let items = built.modules[m].replacen('.', "/", 1) + "/";
            let text = Arc::clone(built.texts.get(m)?);
            let parse = hd_syntax::parse(text.as_bytes());
            Some((items, text, parse))
        });
        let positions = built.positions(&mut hd_driver::PositionPool::default());
        let mut nodes = HashMap::default();
        for (path, bytes) in m.map_or_else(Vec::new, |m| built.bodies(m)) {
            // No line has any instruction of a derived instance, whose nodes
            // are of its template's file.
            if let Some(mut own) = hd_tir::body::Stored::of(bytes).and_then(|b| b.nodes()) {
                for (inst, node) in (0..).zip(&mut own) {
                    if positions.line(&path, inst).is_none() {
                        *node = NodeIdx::NONE;
                    }
                }
                nodes.entry(path).or_insert(own);
            }
        }
        Self { module, nodes }
    }

    /// The bytes of the instruction `inst` of the body `item`; `None` for one
    /// of another file or that no source writes.
    #[must_use]
    pub fn span(&self, item: &str, inst: u32) -> Option<(usize, usize)> {
        self.node_span(item, *self.nodes.get(item)?.get(inst as usize)?)
    }

    /// The bytes of the syntax node `node`, in a body of the item `item` as a
    /// pass left it.
    pub(super) fn node_span(&self, item: &str, node: NodeIdx) -> Option<(usize, usize)> {
        let (items, _, parse) = self.module.as_ref()?;
        if !item.starts_with(items) || node == NodeIdx::NONE || node.idx() >= parse.tree.len() {
            return None;
        }
        Some(Self::bytes(parse, node))
    }

    /// The bytes of the declaration of the struct `item`.
    pub(super) fn structure(&self, item: &str) -> Option<(usize, usize)> {
        let (items, text, parse) = self.module.as_ref()?;
        let name = item.strip_prefix(&**items)?;
        let mut declared = parse.tree.root().children();
        let node = declared.find(|n| {
            n.kind() == SyntaxKind::StructDecl
                && parse.tokens.text(n.name_part(&parse.tokens), text) == name
        })?;
        Some(Self::bytes(parse, node.index()))
    }

    fn bytes(parse: &Parse, node: NodeIdx) -> (usize, usize) {
        let (first, last) = parse.tree.span_tokens(node);
        let at = |token| parse.tokens.span(token);
        (at(first).0 as usize, at(last).1 as usize)
    }
}

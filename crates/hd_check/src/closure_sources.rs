//! Definition-site queries for nominal closure diagnostics. Recording a
//! literal while its type is made avoids searching another checked body.

use hd_base::{DefId, FileId, NodeIdx, Span};
use hd_resolve::Src;
use hd_syntax::{NodeRef, SyntaxKind, TokenKind};

pub struct ClosureSource {
    pub span: Span,
    pub location: String,
    pub binding: Option<String>,
}

/// Shared by all checking contexts of a run, including forked bodies.
/// The driver can answer earlier inputs from their cached body metadata.
pub trait ClosureSources: Sync {
    fn record(&self, item: DefId, sub: u32, file: FileId, node: NodeIdx);
    fn lookup(&self, item: DefId, sub: u32) -> Option<ClosureSource>;
}

impl ClosureSources for () {
    fn record(&self, _: DefId, _: u32, _: FileId, _: NodeIdx) {}
    fn lookup(&self, _: DefId, _: u32) -> Option<ClosureSource> {
        None
    }
}

impl ClosureSource {
    #[must_use]
    pub fn new(src: &Src<'_>, file: &str, node: NodeRef<'_>) -> Option<Self> {
        if node.kind() != SyntaxKind::ClosureExpr {
            return None;
        }
        let span = src.span(node);
        let (line, column) = src.line_column(span.lo);
        Some(Self {
            span,
            location: format!("{file}:{line}:{column}"),
            binding: binding_name(src, node),
        })
    }
}

/// An unannotated source binding initialized by this literal.
fn binding_name(src: &Src<'_>, node: NodeRef<'_>) -> Option<String> {
    let tree = &src.parse.tree;
    let parent = tree.node(tree.parent(node.index())?);
    if !matches!(parent.kind(), SyntaxKind::LetStmt | SyntaxKind::BindingExpr) {
        return None;
    }
    let (pat, annot, rhs) = crate::pat::binding_parts(parent);
    if rhs.index() != node.index() || annot.is_some() || pat.kind() != SyntaxKind::BindingPattern {
        return None;
    }
    let name = pat
        .direct_tokens()
        .find(|t| matches!(src.tkind(*t), Some(TokenKind::Ident | TokenKind::RawIdent)))?;
    Some(src.text(name).to_owned())
}

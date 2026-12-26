//! A module's initialization, as the driver stores it.

use hd_base::DefId;
use hd_iface::{Names, Src};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_types::Ty;

/// A top-level binding as a REPL input's interface carries it for later
/// inputs (`cli.repl.declarations.bindings`): its item, whose path names
/// its storage, its final type, whether it was bound with `:=`, so not
/// reassignable, and whether with `let mut`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputBinding {
    pub def: DefId,
    pub ty: Ty,
    pub short: bool,
    pub mutable: bool,
}

/// The hidden item `name` of `owner`: the `Init` body of a module, or a
/// default's value by its parameter or field.
#[must_use]
pub fn default_body_def(names: &Names<'_>, owner: DefId, name: &str) -> DefId {
    names.member(owner, hd_intern::PathKind::Hidden, name)
}

/// The top-level executable statements of a module, in source order. An
/// enum declaration with shared constructor data counts as one: its
/// constructor expressions run at its source position
/// (`data.shared.module-init.order`).
#[must_use]
pub fn init_statements<'t>(src: &Src<'t>) -> Vec<NodeRef<'t>> {
    src.items()
        .filter(|c| {
            matches!(
                c.kind(),
                SyntaxKind::LetStmt
                    | SyntaxKind::ExprStmt
                    | SyntaxKind::AssignmentStmt
                    | SyntaxKind::DiscardStmt
                    | SyntaxKind::ReturnStmt
                    | SyntaxKind::UsingStmt
                    | SyntaxKind::BreakStmt
                    | SyntaxKind::ContinueStmt
            ) || (c.kind() == SyntaxKind::EnumDecl
                && c.descendants()
                    .any(|d| d.kind() == SyntaxKind::VariantSharedData))
        })
        .collect()
}

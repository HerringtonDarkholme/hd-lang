//! A module's initialization, as the driver stores and splits it.

use hd_base::DefId;
use hd_iface::{Names, Src};
use hd_syntax::{NodeRef, SyntaxKind};
use hd_tir::Body;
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

/// One run of a split `Init` body (spec 10 `module.init.cycle.step`):
/// `body` with only the root-block instructions in `insts`, the
/// instructions of a run of consecutive statements, under the item
/// `item`. The other statements' instructions stay, unreached. The
/// module's constant-initialized bindings go with its first run, so the
/// backend finds each once (`module.init.constant`).
#[must_use]
pub fn init_segment(body: &Body, item: DefId, insts: std::ops::Range<u32>) -> Body {
    let mut b = body.clone();
    b.item = item;
    let root = b.sub_root[0] as usize;
    let at = b.data[root][0] as usize;
    // The driver starts only a module's first run at 0.
    if insts.start != 0 {
        b.const_inits.clear();
        b.const_values.clear();
        b.const_words.clear();
    }
    let kids: Vec<u32> = b
        .record(b.data[root][0])
        .iter()
        .copied()
        .filter(|k| insts.contains(k))
        .collect();
    // The record shrinks in place; the words past its new length are
    // never read.
    b.extra[at] = hd_tir::ir::u32_of(kids.len());
    b.extra[at + 1..at + 1 + kids.len()].copy_from_slice(&kids);
    b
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

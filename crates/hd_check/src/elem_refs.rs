//! `e` without parentheses, and the place an element reference `&e[k]`
//! names: an `Index` or `IndexMut` place
//! (spec/lang/13-values-and-references.md, "Element References").

use hd_base::StageResult;
use hd_syntax::{NodeRef, SyntaxKind};
use hd_types::Ty;

use crate::body::Ck;

/// `e` without its parentheses.
pub(crate) fn strip_parens(mut e: NodeRef<'_>) -> NodeRef<'_> {
    while e.kind() == SyntaxKind::ParenExpr {
        let Some(inner) = e.children().next() else {
            break;
        };
        e = inner;
    }
    e
}

impl Ck<'_, '_> {
    /// The place `&e[k]` names: the place `Index` or `IndexMut` lends.
    /// `None` after an error.
    pub(crate) fn elem_operand(
        &mut self,
        e: NodeRef<'_>,
        mutable: bool,
    ) -> StageResult<Option<crate::refs::Operand>> {
        let [base, key] = e.parts();
        if self.trait_index_base(base)? {
            return self.trait_index_place(base, key, e, mutable, None);
        }
        let (br, bt) = self.expr(base, None)?;
        if matches!(self.infer.resolve(self.pool(), bt), Ty::POISON | Ty::NEVER) {
            return Ok(None);
        }
        let (br, bt) = self.deref_index_base(br, bt, base.index());
        self.trait_index_place(base, key, e, mutable, Some((br, bt)))
    }
}

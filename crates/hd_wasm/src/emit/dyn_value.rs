//! Trait value references (`crates/hd_wasm/DESIGN.md` §23.8,
//! §23.19). Their `(data, vtable)` pair preserves the concrete referent's
//! address and names a static dispatch table. Local references borrow the
//! referent; counted references retain their owner. The vtable holds each
//! declared method's adapter slot, then direct supertraits' table addresses.
//! Adapters read the receiver through its address using the method's ABI.

use hd_base::{DefId, StageResult};
use hd_mono::{SlotRecv, Target, TargetKind, VTable, VTableId};
use hd_types::{InternPool, Ty, TyData, TyList};

use crate::layout::{Leaf, kind, mem as mem_of, one_ref_first};
use crate::module::{Module, TraitTable, Val};
use crate::rt::{Helper, RefLayout, RefRead, TypeIdParts};

pub(crate) fn is_dyn(pool: &InternPool, t: Ty) -> bool {
    matches!(pool.get(t), TyData::TraitValue { .. })
}

/// The type `ty` names through any number of references.
pub(crate) fn referent(pool: &InternPool, mut ty: Ty) -> Ty {
    while let TyData::Ref { inner, .. } = pool.get(ty) {
        ty = inner;
    }
    ty
}

/// The trait, at its arguments, whose vtable a value of trait value type
/// `t` holds: a `dyn Any` is laid out as a `dyn Inspectable` (`hd_mono`'s
/// vtable of a coercion to `Any`). `None` for a type of another kind.
pub(crate) fn table_trait(input: &crate::Input<'_>, t: Ty) -> Option<(DefId, TyList)> {
    let TyData::TraitValue { def, args, .. } = input.pool.get(t) else {
        return None;
    };
    let sealed = input.env.decls().sealed();
    Some(if def == sealed.any && sealed.inspectable != DefId::NONE {
        (sealed.inspectable, TyList::EMPTY)
    } else {
        (def, args)
    })
}

/// Trait `trait_` at the arguments that lead `targs`, those of a call of
/// one of its methods.
pub(crate) fn called_trait(
    input: &crate::Input<'_>,
    trait_: DefId,
    targs: TyList,
) -> (DefId, TyList) {
    let targs = input.pool.list_items(targs);
    let n = input.env.trait_arity(trait_).min(targs.len());
    (trait_, input.pool.list(&targs[..n]))
}

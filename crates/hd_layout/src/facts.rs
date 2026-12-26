//! Type facts the ownership passes and the optimizer read from a type's
//! layout: whether it is counted, a reference's target and ownership,
//! the parts a value holds in place, and the referents a promoted copy
//! may take by value.

use hd_mono::ProgramEnv;
use hd_types::{InternPool, Ty, TyData};

use crate::{Kind, kind};

/// Whether `ty` needs ownership tracking: a counted leaf or a Drop hook.
/// This answers the ownership passes' `OwnCx::counted` query for a concrete type.
#[must_use]
pub fn counted_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    crate::holds_drop(pool, env, ty) || crate::tracked(pool, env, ty)
}

/// A reference's concrete target type, including counted and trait references.
#[must_use]
pub fn reference_target_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<Ty> {
    match kind(pool, env, ty) {
        Kind::Ref { target, .. } => Some(target),
        Kind::Value => None,
    }
}

/// A reference's ownership from one normalized layout query: None for a
/// non-reference, false for a local loan, true for a counted owner.
#[must_use]
pub fn reference_ownership(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<bool> {
    match kind(pool, env, ty) {
        Kind::Ref { whole, .. } => Some(whole),
        Kind::Value => None,
    }
}

/// The referent of `t` when a reference of type `t` may be passed by
/// value (§23.40): a thin, read-only reference to a value held in
/// locals with no counted leaf and at most four scalar values, such as a
/// number, a `bool`, a `char`, or a small struct or tuple of them.
#[must_use]
pub fn promotable_referent(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<Ty> {
    lent_referent(pool, env, t).filter(|&target| !crate::tracked(pool, env, target))
}

/// [`promotable_referent`], counted parts allowed: the referent of a
/// reference a promoted copy may take by value, lent with no count
/// (§23.40), such as a `string` or a small struct holding one.
#[must_use]
pub fn lent_referent(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<Ty> {
    small_referent(pool, env, t).filter(|&r| !crate::holds_drop(pool, env, r))
}

fn small_referent(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<Ty> {
    let t = crate::strip_newtype(pool, env, t);
    let TyData::Ref {
        inner,
        mutable: false,
        ..
    } = pool.get(t)
    else {
        return None;
    };
    let target = crate::strip_newtype(pool, env, inner);
    if matches!(
        pool.get(target),
        TyData::TraitValue { .. } | TyData::Ref { .. }
    ) {
        return None;
    }
    let n = crate::vals(pool, env, target).ok()?.len();
    if !(1..=4).contains(&n) {
        return None;
    }
    // Layout erases newtypes, but promotion keeps the declared referent:
    // a path through &Meters must still step through its one field.
    Some(inner)
}

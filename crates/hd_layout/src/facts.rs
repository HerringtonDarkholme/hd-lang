//! Type facts the ownership passes and the optimizer read from a type's
//! layout: whether it is counted, a reference's target and ownership,
//! the parts a value holds in place, and the referents a promoted copy
//! may take by value.

use hd_mono::ProgramEnv;
use hd_types::AdtId;
use hd_types::{InternPool, Ty, TyData};

use crate::{Kind, kind};

/// The types a value of `ty` holds by value, `ty` stripped of newtypes
/// first: a tuple's or a union's members, a value enum's payload fields,
/// a struct's fields (`crate::value_parts`). A collection, a reference
/// or a scalar holds none in place.
#[must_use]
pub fn value_part_types(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Vec<Ty> {
    crate::value_parts(pool, env, crate::strip_newtype(pool, env, ty))
}

/// Whether `ty` needs ownership tracking: a counted leaf or a Drop hook.
/// This answers the ownership passes' `OwnCx::counted` query for a concrete type.
#[must_use]
pub fn counted_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    crate::holds_drop(pool, env, ty) || crate::tracked(pool, env, ty)
}

/// Whether the value's representation is one counted address at word zero.
#[must_use]
pub fn single_counted_address_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    crate::vals(pool, env, ty).is_ok_and(|vs| vs == [crate::Val::pointer(pool.target())])
        && crate::one_ref_first(pool, env, ty)
}

/// Whether the concrete type is a thin counted reference to a whole object.
#[must_use]
pub fn thin_counted_reference_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    matches!(
        kind(pool, env, ty),
        Kind::Ref {
            whole: true,
            fat: false,
            ..
        }
    )
}

/// A reference's concrete target type, including counted and trait references.
#[must_use]
pub fn reference_target_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> Option<Ty> {
    match kind(pool, env, ty) {
        Kind::Ref { target, .. } => Some(target),
        Kind::Value => None,
    }
}

/// Whether every counted value of `ty` the ownership passes track is a
/// local reference's, thin or a `&dyn`, which counts nothing, with no
/// `std.rt.Drop` to run.
#[must_use]
pub fn plain_reference_type(pool: &InternPool, env: &dyn ProgramEnv, ty: Ty) -> bool {
    !crate::holds_drop(pool, env, ty)
        && crate::tracked(pool, env, ty)
        && !crate::counted(pool, env, ty)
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

/// Whether a same-value coercion or read from `from` to `to` lends a
/// counted reference as a local one (`ref.convert.lend`), which the
/// ownership passes' `OwnCx::lends` treats as no consumer: a thin `*T` as
/// a thin `&T`, one address, or a fat `*dyn Tr` as a `&dyn Tr`
/// (`trait.dyn.ref.counted.lend`), the same trait value, whose object word
/// lends as a thin address does and whose table word goes along.
#[must_use]
pub fn lending_types(pool: &InternPool, env: &dyn ProgramEnv, from: Ty, to: Ty) -> bool {
    matches!(
        (kind(pool, env, from), kind(pool, env, to)),
        (
            Kind::Ref {
                whole: true,
                fat: a,
                ..
            },
            Kind::Ref {
                whole: false,
                fat: b,
                ..
            },
        ) if a == b
    )
}

/// The parts of a value of `ty`, which names no parameter, laid out in
/// this backend's locals (`Kind::Value`), into `out`: a newtype's
/// one field, a struct's fields, a tuple's members, or the payload of
/// variant `variant` of an enum that does not contain itself. False for
/// any other type, whose parts no `move` or `Drop` can take one by one:
/// a scalar, a string, a list, a map, a trait or function value, a
/// reference, a recursive enum. The ownership passes'
/// `OwnCx::parts`.
pub fn in_place_parts(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    ty: Ty,
    variant: Option<u32>,
    out: &mut Vec<Ty>,
) -> bool {
    out.clear();
    let t = ty;
    if let TyData::Adt(AdtId::Declared(def), args) = pool.get(t)
        && let Some(base) = env.newtype_base(def)
    {
        if variant.is_some() {
            return false;
        }
        out.push(hd_mono::subst(pool, env, def, args, base));
        return true;
    }
    if !matches!(kind(pool, env, t), Kind::Value) {
        return false;
    }
    let s = crate::strip_newtype(pool, env, t);
    if matches!(pool.get(s), TyData::Adt(AdtId::Product { .. }, _)) {
        out.extend(crate::tuple_members(pool, s));
        return variant.is_none();
    }
    if let Some(vs) = crate::variants(pool, env, s) {
        let Some(fs) = variant.and_then(|v| vs.get(v as usize)) else {
            return false;
        };
        out.extend(fs.iter().copied());
        return true;
    }
    match pool.get(s) {
        TyData::Adt(AdtId::Declared(def), args)
            if variant.is_none()
                && env.std_kind(def) == hd_mono::layout::StdKind::Other
                && env.is_struct(def) =>
        {
            let Some(fs) = env.data_fields(def) else {
                return false;
            };
            out.extend(
                fs.into_iter()
                    .map(|f| hd_mono::subst(pool, env, def, args, f)),
            );
            true
        }
        _ => false,
    }
}

/// Classifies all variants of an in-place enum in one layout query.
/// Each flag says that the variant has no counted field. As with
/// `in_place_parts(_, Some(_), _)`, newtypes and references do not
/// expose variants. The caller excludes open types and runtime Drop hooks.
pub fn in_place_empty_variants(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    ty: Ty,
    out: &mut Vec<bool>,
    mut counted: impl FnMut(Ty) -> bool,
) {
    out.clear();
    if matches!(pool.get(ty), TyData::Adt(AdtId::Declared(def), _) if env.newtype_base(def).is_some())
        || !matches!(kind(pool, env, ty), Kind::Value)
    {
        return;
    }
    if let Some(variants) = crate::variants(pool, env, ty) {
        out.extend(
            variants
                .iter()
                .map(|fields| !fields.iter().copied().any(&mut counted)),
        );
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

/// The small referent of `t`, as [`lent_referent`] gives it, that holds
/// a value with a `std.rt.Drop` (a `Buffer`, a `List`): a value no
/// copy may take but where nothing can drop it while the copy reads it,
/// through its caller's reference parameter (`hd_opt::inline`).
#[must_use]
pub fn rooted_referent(pool: &InternPool, env: &dyn ProgramEnv, t: Ty) -> Option<Ty> {
    small_referent(pool, env, t).filter(|&r| crate::holds_drop(pool, env, r))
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

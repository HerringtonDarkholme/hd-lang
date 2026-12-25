//! Pointer loans and the access checks on an object's borrow state (model
//! A of `docs/compiler/ownership.md#pointer-loans-model-a`, #1336). Every counted object
//! keeps its loans in descriptor bits 16 to 21 (§23.4): bits 16 to 20
//! count shared loans and bit 21 marks an exclusive one.
//!
//! **Loans.** A reference bound to a local (a holder: the binding, or a
//! struct, tuple or variant holding the reference) whose place crosses
//! `*T` objects `o1 … on` takes a shared loan on `o1 … o(n-1)` and, on
//! `on`, a shared loan for `&` or an exclusive one for `&mut`. The `Ref`'s
//! checks are the loans' begin checks; the store into the holder adds the
//! loans, and the holder's release, which the ownership passes place
//! after its last use as a `Drop`, ends them. A copy of a shared holder
//! takes loans of its own on the same objects; a move passes them over.
//!
//! **Checks.** Before a write or a `&mut` through a `*T`, the object it
//! reaches must have no loan; before a read or a `&`, no exclusive loan.
//! Each `*T` before the last on a place is read to reach the next, so its
//! object takes the read check. A conflict panics `borrow-conflict`.
//!
//! **Own loans.** A function's loans taken through a pointer local (the
//! root local and the path to the pointer) are known to it: an access
//! through the same pointer compares the state with them instead of 0.
//! The checker already rejects an access that overlaps one of its own
//! references (`ref.excl.place`), so what remains through that pointer is
//! apart from it (`docs/compiler/ownership.md#pointer-loans-model-a`). A local per pointer
//! holds the sum.
//!
//! A type no loan may hold needs no check ([`Module::lent`]), so a place
//! that crosses no `*T`, or only `*T`s to such types, emits nothing.
//! Passing a pointer is no access.
//!
//! **Root objects.** A variable a closure shares lives in a cell, an
//! object with a descriptor, which a place rooted at the variable crosses
//! before its first step ([`ROOT`]): a reference into the variable takes
//! a loan on the cell, and each use of it, in the closure or in its own
//! function, checks it, so a closure cannot change a variable under a
//! reference. A top-level binding that is an object ([`Module::objects`])
//! is crossed the same way, at its static slot.
//!
//! **Call loans.** A call's argument takes a loan from its evaluation to
//! the call's return: a `Ref` that crosses a `*T`, and a `*T` that the
//! callee's parameter takes as a `&T` or `&mut T`, on its whole object. A
//! `&mut self` receiver is shared until the call begins, when it becomes
//! exclusive (two-phase). A closure argument takes over the loans of the
//! holders it captures until the call returns. A holder of a call's
//! result takes loans on the argument's objects and on the object the
//! result points into; a reborrow through a holder takes its loans.
//!
//! **Suspension.** A suspending body's frame saves every local, the
//! loans' too, so a loan held across a suspension stays held while the
//! task waits. A task that unwinds ends its loans at its exits; a frame
//! released before it starts holds none.

use hd_layout::field_ty;
use hd_mono::{ProgramEnv, Target};
use hd_tir::ir::{Body, Proj, Tag};
use hd_tir::own::pointer::root_ty;
use hd_types::{InternPool, Ty, TyData};

use super::excl::{call_args, call_info};
use crate::layout::{Kind, kind, ref_mutable, strip_newtype, variants};

/// The `*T` dereferences on `steps` from a value of type `root`: each
/// step's index and the type of the object it reaches. The walk stops at
/// a step it cannot type.
pub(super) fn crossings(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    root: Ty,
    steps: &[Proj],
) -> Vec<(usize, Ty)> {
    walk_crossings(pool, env, root, steps).0
}

/// [`crossings`], and the type `steps` reach when the walk types them all.
fn walk_crossings(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    root: Ty,
    steps: &[Proj],
) -> (Vec<(usize, Ty)>, Option<Ty>) {
    let mut out = Vec::new();
    let mut ty = root;
    let mut k = 0;
    while k < steps.len() {
        let next = match steps[k] {
            Proj::Field(f) => field_ty(pool, env, ty, f),
            Proj::Variant(v) => {
                k += 1;
                let Some(Proj::Field(f)) = steps.get(k) else {
                    break;
                };
                variants(pool, env, ty).and_then(|vs| vs.get(v as usize)?.get(*f as usize).copied())
            }
            Proj::Deref => match kind(pool, env, ty) {
                Kind::Ref { target, fat, whole } => {
                    if whole && !fat {
                        out.push((k, target));
                    }
                    Some(target)
                }
                Kind::Value => None,
            },
        };
        let Some(next) = next else {
            return (out, None);
        };
        ty = next;
        k += 1;
    }
    (out, (k == steps.len()).then_some(ty))
}

/// `selfhost/src/emit/loan.hd`, of module `m`.
pub(crate) fn lent_dyn(m: &crate::module::Module, tr: hd_base::DefId) -> Option<bool> {
    (m.dyn_types.get(&tr).into_iter().flatten())
        .filter_map(|t| m.lent.get(t).copied())
        .reduce(|a, b| a || b)
}

/// The trait of a call's receiver read `v` that reads a trait value
/// through a `*dyn Tr` or `*mut dyn Tr` (`Read [*$t]`): such a receiver
/// lends the object at the pointer's data address, of one of the types
/// [`Module::dyn_types`] lists for the trait.
pub(crate) fn dyn_receiver(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    b: &Body,
    v: usize,
) -> Option<hd_base::DefId> {
    if !matches!(b.tags[v], Tag::Read | Tag::Ref) {
        return None;
    }
    let p = b.decode_place(b.data[v][0])?;
    let (Some(Proj::Deref), Some(root)) = (p.proj.last(), root_ty(b, p.root)) else {
        return None;
    };
    let pointer = walk_crossings(pool, env, root, &p.proj[..p.proj.len() - 1]).1?;
    let Kind::Ref {
        target,
        fat: true,
        whole: true,
    } = kind(pool, env, pointer)
    else {
        return None;
    };
    match pool.get(strip_newtype(pool, env, target)) {
        TyData::TraitValue { def, .. } => Some(def),
        _ => None,
    }
}

/// The receiver reads among body `id`'s calls that lend a whole pointer
/// as `&self` or `&mut self` (`ref.excl.alias.call-loan`), in one pass
/// over the body's resolved calls. A top-level binding such a read starts at is reached by
/// a reference, as by a `Ref` (`ref.excl.alias.global`).
pub(crate) fn lent_receiver_reads(
    input: &crate::Input<'_>,
    id: hd_base::InstId,
    b: &Body,
) -> hd_base::HashSet<usize> {
    let mut out = hd_base::HashSet::default();
    // Only a `Call` with a resolved target has an auto-ref receiver, and
    // each one has an entry here, so the walk visits the calls alone.
    for (&instruction, target) in &input.collected.calls[id.idx()] {
        let i = instruction as usize;
        let Some(Some(mutable)) = call_info(input, b, i, Some(target)) else {
            continue;
        };
        let Some(&a) = call_args(b, instruction).first() else {
            continue;
        };
        let Some(v) = b.direct_value(a).filter(|&v| b.tags[v] == Tag::Read) else {
            continue;
        };
        let lent = pointer_lent(input.pool, input.env, None, b.ty[v], 0, Some(mutable)).is_some()
            || dyn_receiver(input.pool, input.env, b, v).is_some();
        if lent {
            out.insert(v);
        }
    }
    out
}

/// The parameter types of a call to `target`, as the callee instance's
/// own body has them ([`crate::emit::callee_params`]): a direct call's.
pub(super) fn call_params(
    input: &crate::Input<'_>,
    facts: &crate::module::Facts,
    target: Option<&Target>,
) -> Vec<Ty> {
    match target {
        Some(Target::Call(c) | Target::CrossingNumber { call: c, .. }) => {
            super::params_of(input, facts.instance(c.key), c.item, c.args)
        }
        _ => Vec::new(),
    }
}

/// Whether argument `k` of a call, declared as `param` and made of a
/// value of type `value`, lends a whole `*T` object as a local reference:
/// a `*T` where the parameter is `&T` or `&mut T`, or an auto-ref receiver
/// (`receiver`, its mutability). Gives whether it lends `&mut`, and
/// whether that is a two-phase receiver.
pub(super) fn pointer_lent(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    param: Option<Ty>,
    value: Ty,
    k: usize,
    receiver: Option<bool>,
) -> Option<(bool, bool)> {
    let Kind::Ref {
        whole: true,
        fat: false,
        ..
    } = kind(pool, env, value)
    else {
        return None;
    };
    if let (0, Some(m)) = (k, receiver) {
        return Some((m, m));
    }
    let param = param?;
    match kind(pool, env, param) {
        Kind::Ref {
            whole: false,
            fat: false,
            ..
        } => Some((ref_mutable(pool, env, param), false)),
        _ => None,
    }
}

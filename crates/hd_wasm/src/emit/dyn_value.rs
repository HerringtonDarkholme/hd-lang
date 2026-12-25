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

/// The canonical descriptor for `t`, addressed by the one-word `TypeId`
/// (std's `struct TypeId: info: Ptr[TypeInfo]`).
fn type_id_parts(input: &crate::Input<'_>, t: Ty) -> TypeIdParts {
    TypeIdParts {
        name: hd_mono::type_name(input.pool, input.env, t),
        shown: hd_mono::printed_type_name(input.pool, input.env, t),
    }
}

/// Whether a value of type `from` is the data word of a trait value made of
/// it, as one counted address is; any other is boxed.
fn is_data(input: &crate::Input<'_>, from: Ty) -> StageResult<bool> {
    let vs = crate::layout::vals(input.pool, input.env, from)?;
    Ok(vs == [Val::pointer(input.pool.target())] && one_ref_first(input.pool, input.env, from))
}

/// The error of a vtable that a unit asks for and its instance does not
/// make.
pub(crate) fn no_table() -> hd_base::NotImplemented {
    hd_base::NotImplemented::bug(
        hd_base::Stage::Emit,
        "a unit asks for a vtable its instance does not make",
    )
}

/// The module's number of vtable `ask`, which a unit of instance `id` names
/// ([`crate::module::Module::merge`]): the table collection recorded at the
/// coercion, for its payload's representation.
pub(crate) fn trait_table(
    input: &crate::Input<'_>,
    m: &mut Module,
    id: hd_base::InstId,
    ask: TraitTable,
) -> StageResult<usize> {
    let Some(&Target::VTable(root)) = input.collected.calls[id.idx()].get(&ask.at) else {
        return Err(no_table());
    };
    let mem = mem_of(input.pool, input.env, ask.from)?;
    let leaves = (!is_data(input, ask.from)?).then_some(&mem.leaves[..]);
    vtable_of(input, m, root, leaves, ask.from)
}

/// Emit each reached DAG node once per link/payload representation.
/// Explicit postorder frames keep native stack depth independent of input.
fn vtable_of(
    input: &crate::Input<'_>,
    m: &mut Module,
    root: VTableId,
    leaves: Option<&[Leaf]>,
    from: Ty,
) -> StageResult<usize> {
    let boxed = leaves.is_some();
    let mut stack = vec![(root, 0usize)];
    while let Some((id, next)) = stack.last_mut() {
        let key = (*id, from, boxed);
        hd_mono::work::dyn_emit(1);
        if m.dyn_vtables.contains_key(&key) {
            stack.pop();
            continue;
        }
        let table = &input.collected.vtables[id.0];
        if let Some(&parent) = table.parents.get(*next) {
            *next += 1;
            if !m.dyn_vtables.contains_key(&(parent, from, boxed)) {
                stack.push((parent, 0));
            }
            continue;
        }
        let parents = table
            .parents
            .iter()
            .map(|parent| m.dyn_vtables[&(*parent, from, boxed)])
            .collect();
        let vtable = vtable_node(input, m, table, leaves, from, parents)?;
        m.dyn_vtables.insert(key, vtable);
        stack.pop();
    }
    Ok(m.dyn_vtables[&(root, from, boxed)])
}

fn vtable_node(
    input: &crate::Input<'_>,
    m: &mut Module,
    table: &VTable,
    leaves: Option<&[Leaf]>,
    from: Ty,
    parents: Vec<usize>,
) -> StageResult<usize> {
    // Collection reads through only a payload that is a reference.
    let read = match kind(input.pool, input.env, from) {
        crate::layout::Kind::Ref { target, .. } if table.recv.contains(&SlotRecv::ReadThrough) => {
            Some(RefRead {
                value: ref_layout(input, m, target)?,
            })
        }
        _ => None,
    };
    let methods = hd_mono::slot_methods(input.env, table.trait_);
    let collected = input.collected;
    let mut slots = Vec::new();
    for ((method, t), recv) in methods.iter().zip(&table.slots).zip(&table.recv) {
        hd_mono::work::dyn_emit(1);
        let env = input.env;
        // A method no call through a trait value names has no slot
        // (`Collected::slots`), and collection left its target out.
        let kept = hd_mono::slot_kept(
            env,
            collected.all_slots,
            &collected.dyn_methods,
            table.trait_,
            *method,
        );
        let t = match (kept, t) {
            (false, _) => continue,
            (true, Some(t)) => t,
            (true, None) => {
                return Err(hd_base::NotImplemented::bug(
                    hd_base::Stage::Emit,
                    "a kept vtable slot without its target",
                ));
            }
        };
        // The vtable's `runtime_type` answers the type the vtable is
        // built at (trait.inspect.dynamic).
        if let TargetKind::Builtin {
            self_ty,
            op: Some(hd_base::BuiltinOp::RuntimeType),
        } = t.kind
        {
            let recorded = match input.pool.get(self_ty) {
                TyData::Ref { inner, .. } => inner,
                _ => self_ty,
            };
            let parts = type_id_parts(input, recorded);
            slots.push(Helper::RuntimeType(parts));
            continue;
        }
        let read = read
            .clone()
            .filter(|_| matches!(recv, SlotRecv::ReadThrough));
        let leaves = leaves.map(<[Leaf]>::to_vec);
        let at = (*recv, from);
        slots.push(slot_call(input, m, (*method, t), at, leaves, read, None)?);
    }
    crate::drive::vtable(input, m, table.trait_, slots, parents)
}

/// The vtable slot of `method` over target `t` for a payload of type
/// `from`, which it passes as `recv` says: a [`Helper::DynRead`] through
/// `read`, else a [`Helper::DynSlot`] with the payload loaded as `leaves`,
/// or with vtable `table`.
pub(crate) fn slot_call(
    input: &crate::Input<'_>,
    m: &mut crate::module::Module,
    (method, t): (hd_base::DefId, &hd_mono::CallTarget),
    (recv, from): (SlotRecv, Ty),
    leaves: Option<Vec<Leaf>>,
    read: Option<RefRead>,
    table: Option<usize>,
) -> StageResult<Helper> {
    let (pool, env) = (input.pool, input.env);
    let mut params = Vec::new();
    // Counts the target needs from the slot's lent receiver
    // and borrowed arguments. Owned cold parameters and inline
    // Drop values arrive with their counts.
    let mut receiver = None;
    let mut own = Vec::new();
    // Value arguments the call hands in but its target only
    // borrows, released once it has returned, with Drop hooks.
    let mut given = Vec::new();
    let tys = super::callee_params(input, m, t.key, t.item, t.args);
    // cost: retain u32 ordinals in the existing slot parameter walk.
    for (k, mut pt) in (0..=u32::MAX).zip(tys) {
        if k == 0 {
            // The receiver: a reference, or the value the slot
            // passes, the payload or what its reference reads. A
            // local reference (`&self`, `&mut self`) borrows; a
            // counted one (`*self`, `*mut self`) is the payload,
            // whose count the target may keep, as any value's.
            match kind(pool, env, pt) {
                crate::layout::Kind::Ref { whole: false, .. } => {
                    receiver = Some(crate::rt::Counted::None);
                    continue;
                }
                crate::layout::Kind::Ref { .. } => {}
                crate::layout::Kind::Value => {
                    pt = match (recv, kind(pool, env, from)) {
                        (SlotRecv::ReadThrough, crate::layout::Kind::Ref { target, .. }) => target,
                        _ => from,
                    };
                }
            }
        }
        let cold = env.cold_transfers(t.item, pt);
        let mode = (env.parameter_mode(pt, false)).with_lends(t.lends, k as usize);
        let target_pass = if cold {
            crate::layout::pass(pool, env, true, pt)
        } else {
            crate::layout::pass_mode(pool, env, true, pt, mode)
        };
        let w = match target_pass {
            crate::layout::Pass::Owned
                if !env.suspends(t.item) || cold || crate::layout::holds_drop(pool, env, pt) =>
            {
                crate::rt::counted_of(input, m, pt)?
            }
            _ => crate::rt::Counted::None,
        };
        if k == 0 {
            receiver = Some(w);
            continue;
        }
        let vs = crate::layout::vals(pool, env, pt)?;
        // ruled out: a value of at most limits::VALUE_SIZE bytes has fewer
        // than 2^32 values, and a signature fewer than 2^32 parameters.
        let n = u32::try_from(vs.len()).expect("values");
        if matches!(
            crate::layout::pass(pool, env, true, pt),
            crate::layout::Pass::Owned
        ) && (env.cold_transfers(method, pt) || crate::layout::holds_drop(pool, env, pt))
        {
            if !w.counts() {
                given.push((k - 1, ref_layout(input, m, pt)?));
            }
            own.push((n, crate::rt::Counted::None));
        } else {
            own.push((n, w));
        }
        params.extend(vs);
    }
    // A method with a row takes its caller's context last
    // (`ctx.rs`), in which the slot looks up its target's keys.
    let ctx = if super::ctx::slot_ctx(pool, env, method) {
        params.push(m.ptr());
        let keys = hd_mono::declared_row_keys(pool, env, t.item, t.args);
        Some(crate::rt::SlotCtx {
            ids: keys
                .into_iter()
                .map(|k| super::ctx::key_id(input, k))
                .collect(),
            forward: hd_mono::has_row_params(env, t.item),
        })
    } else {
        None
    };
    // A suspending method's slot builds its cold frame.
    let results = if env.suspends(t.item) {
        vec![m.ptr()]
    } else {
        crate::layout::vals(pool, env, t.ret)?
    };
    let retained_result = if env.return_loan_parameter(t.item, t.args).is_some() {
        crate::rt::counted_of(input, m, t.ret)?
    } else {
        crate::rt::Counted::None
    };
    if t.kind != TargetKind::Instance {
        // A compiler-supplied method has no instance to call.
        let mut all = vec![m.ptr()];
        all.extend(params);
        return Ok(Helper::DynTrap {
            params: all,
            results,
        });
    }
    let receiver = receiver.ok_or_else(|| {
        hd_base::NotImplemented::bug(
            hd_base::Stage::Emit,
            "a dynamic slot target has no receiver parameter",
        )
    })?;
    Ok(if let Some(read) = read {
        Helper::DynRead {
            target: t.key,
            retained_result,
            read,
            params,
            results,
            receiver,
            own,
            given,
            ctx,
        }
    } else {
        Helper::DynSlot {
            target: t.key,
            body: false,
            retained_result,
            leaves,
            table,
            params,
            results,
            receiver,
            own,
            given,
            ctx,
        }
    })
}

/// The layout of a value of type `ty` at a reference's address.
pub(super) fn ref_layout(
    input: &crate::Input<'_>,
    m: &mut crate::module::Module,
    ty: Ty,
) -> StageResult<RefLayout> {
    let mem = mem_of(input.pool, input.env, ty)?;
    Ok(RefLayout {
        size: mem.size,
        leaves: mem.leaves,
        counted: crate::rt::counted_of(input, m, ty)?,
    })
}

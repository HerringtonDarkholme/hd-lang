//! Trait value references (`crates/hd_wasm/DESIGN.md` §23.8,
//! §23.19). Their `(data, vtable)` pair preserves the concrete referent's
//! address and names a static dispatch table. Local references borrow the
//! referent; counted references retain their owner. The vtable holds each
//! declared method's adapter slot, then direct supertraits' table addresses.
//! Adapters read the receiver through its address using the method's ABI.

use crate::op::Op as I;
use hd_base::{DefId, StageResult};
use hd_mono::dyn_graph::DynPaths;
use hd_mono::{SlotRecv, Target, TargetKind, VTable, VTableId};
use hd_types::{InternPool, Ty, TyData, TyList};

use super::Em;
use super::refs::ref_layout;
use super::value::Src;
use crate::layout::{Leaf, LeafOps as _, Part, kind, mem as mem_of, one_ref_first};
use crate::module::{HEAP, Ins, Module, TraitTable, Val, mem};
use crate::rt::{Helper, RefRead, TypeIdParts};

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

impl Em<'_, '_, '_> {
    fn is_dyn(&self, t: Ty) -> bool {
        is_dyn(self.pool(), t)
    }

    pub(super) fn dyn_value_ty(&self, ty: Ty) -> Ty {
        referent(self.pool(), ty)
    }

    /// The trait value that `value`, perhaps through more references,
    /// reaches: its type, locals holding its data/vtable pair, and whether
    /// they were loaded from storage. A load can borrow; the ownership
    /// pass states any count its caller must acquire.
    pub(super) fn read_dyn_value(&mut self, value: u32) -> StageResult<(Ty, Vec<u32>, bool)> {
        let mut ty = self.ty_of(value);
        // The caller tests that `dyn_value_ty` strips references from
        // `value`'s type to a trait value.
        let target = self.dyn_value_ty(ty);
        let mut ls = self.computed(value);
        let mut loaded = false;
        // Each thin reference is the address of the next one.
        while let Some((next_ty, false)) = self.cx().reference(ty) {
            let m = mem_of(self.pool(), self.env(), next_ty)?;
            let next: Vec<u32> = m.leaves.iter().map(|l| self.f.local(l.val)).collect();
            for (l, x) in m.leaves.iter().zip(&next) {
                self.f.get(ls[0]);
                self.f.op(l.load(0));
                self.f.set(*x);
            }
            ls = next;
            ty = next_ty;
            loaded = true;
        }
        Ok((target, ls, loaded))
    }

    /// `Coerce` of value `a` to the trait value `i` (`Supertrait`,
    /// `RefToTraitValue`): a value takes the vtable
    /// collection recorded at its type; a trait value, which collection
    /// gives none, widens.
    pub(super) fn trait_value(&mut self, i: u32, a: u32) -> StageResult<()> {
        let from = self.ty_of(a);
        if !matches!(self.calls.get(&i), Some(Target::VTable(_))) {
            return self.widen(i, a);
        }
        let vs = self.vals(from)?;
        let direct = is_data(self.input, from)?;
        if direct || vs.is_empty() {
            // A value of no Wasm values needs no box: its slots load
            // nothing. A value that is one counted address is the data
            // itself, never a copy, so
            // an element reference's identity base is its list's buffer.
            if direct {
                self.comp(a, 0)?;
            } else {
                self.f.addr_const(0);
            }
            let vt = self.m.trait_table(i, from);
            self.f.push(Ins::VTable(vt));
            // A local reference counts nothing (`ref.count.local`): the
            // trait value made from one borrows its referent too.
            // A local reference has no count for the trait value to take.
            let borrowed = !self.has_result_retain(i) && direct && !self.counted(from);
            if borrowed {
                self.loans.insert(i);
            }
            return self.store(i);
        }
        let src = Src::Ref(a);
        let m = mem_of(self.pool(), self.env(), from)?;
        let cyclic = self.cyclic_holding(&[from]);
        let counted = self.typed_parts(from)?;
        let at = self.object_parts(&m, counted.clone(), cyclic, false);
        let part = Part {
            first: 0,
            count: m.leaves.len(),
            offset: 0,
        };
        self.store_part(at, &m, part, &src)?;
        self.retain_fields(at, &m, counted);
        let vt = self.m.trait_table(i, from);
        self.f.get(at);
        self.f.push(Ins::VTable(vt));
        // A new box arrives with its count.
        self.store(i)
    }

    /// `RefAsProvider` (`crates/hd_wasm/DESIGN.md` §15.2, "Providers of
    /// reference traits"): the trait value reference `a` installed as a
    /// provider. A reference to a trait value is that trait value
    /// (`refs.rs`), so the provider is `a` itself, which `ProviderAsRef`
    /// reads back. Checking coerces `a` to a reference to the key's trait
    /// value first.
    /// `RefDyn` or provider coercion `i` of a `&dyn`, a local reference, which counts nothing
    /// (`ref.count.local`), made from value `tail`, which it or `user`
    /// consumes: one that holds a count, as a copy or a provider's, is a value the reference owns,
    /// which its `Drop` releases ([`Em::owned_refs`]), as a thin local
    /// reference owns the new object it made.
    pub(super) fn own_dyn_value(&mut self, i: u32, tail: u32, user: u32) {
        if self.fat_local_ref(self.ty(i))
            && hd_tir::ir::Ref(tail).as_inst().is_some()
            && self
                .uses
                .consumer
                .get(tail as usize)
                .is_some_and(|&c| c == user || c == i)
            && !self.loans.contains(&tail)
            && self.counted(self.ty_of(tail))
        {
            self.owned_refs.insert(i);
        }
    }

    pub(super) fn ref_as_provider(&mut self, i: u32, a: u32) -> StageResult<()> {
        self.push(a)?;
        self.store(i)
    }

    fn type_id_parts(&self, t: Ty) -> TypeIdParts {
        type_id_parts(self.input, t)
    }

    /// The builtin `runtime_type` of a `self_ty` value `recv`: a concrete
    /// value's recorded type is its static type (trait.inspect.static); a
    /// trait value's is its vtable's `runtime_type` (trait.inspect.dynamic).
    pub(super) fn runtime_type(&mut self, i: u32, self_ty: Ty, recv: u32) -> StageResult<()> {
        if !self.is_dyn(self_ty) {
            let parts = self.type_id_parts(self_ty);
            self.f.helper(Helper::TypeIdOf(parts));
            return self.store(i);
        }
        // Checking gives a trait value `runtime_type` only when its trait
        // extends `Inspectable`.
        let steps = self.inspectable_steps(self_ty)?;
        self.comp(recv, 0)?;
        self.comp(recv, 1)?;
        for at in steps {
            self.f.vtable_step(at);
        }
        self.f.op(I::I32Load(mem(HEAP, 0, 2)));
        let p = self.f.ptr();
        self.f.call_indirect(vec![p], vec![p]);
        self.store(i)
    }

    /// `TypeId::of::[T]()` (`type_id_of`): a new `TypeId` of `T`.
    pub(super) fn type_id_of(&mut self, i: u32, targs: hd_types::TyList) -> StageResult<()> {
        // `TypeId::of[T]`.
        let t = self.pool().list_items(targs)[0];
        let parts = self.type_id_parts(t);
        self.f.helper(Helper::TypeIdOf(parts));
        self.store(i)
    }

    /// Recover the original reference payload after an exact type test.
    /// `downcast_ref[T](&self) -> (&T)?` and `downcast_mut`, of an
    /// `impl dyn Inspectable` or `impl dyn Error` in std.
    pub(super) fn downcast(
        &mut self,
        i: u32,
        targs: hd_types::TyList,
        recv: u32,
        proven: bool,
    ) -> StageResult<()> {
        let Some(target) = self.pool().sole_arg(self.ty(i), self.env().option()) else {
            // ruled out: the intrinsic's shape (`Opt`) checks its result.
            unreachable!("a recovery intrinsic returns `(&T)?`");
        };
        let concrete = self.pool().list_items(targs)[0];
        let recv_t = self.ty_of(recv);
        // The receiver is a trait value or a reference to one.
        let value_t = self.cx().reference(recv_t).map_or(recv_t, |(t, _)| t);
        if !self.is_dyn(value_t) {
            if hd_mono::type_name(self.pool(), self.env(), recv_t)
                == hd_mono::type_name(self.pool(), self.env(), target)
            {
                return self.new_variant(i, 1, &[Src::Ref(recv)]);
            }
            return self.new_variant(i, 0, &[]);
        }
        // A reference to a trait value is that trait value (`refs.rs`).
        let [data, table] = self.f.locals([self.f.ptr(); 2]);
        self.comp(recv, 0)?;
        self.f.set(data);
        self.comp(recv, 1)?;
        self.f.set(table);
        // `Inspectable` and `Error < Inspectable` reach `Inspectable`.
        let same = self.f.local(Val::I32);
        if proven {
            self.f.i32(1);
        } else {
            let steps = self.inspectable_steps(value_t)?;
            let want = self.type_id_parts(concrete);
            // The payload's recorded descriptor and T's canonical descriptor.
            self.f.get(data);
            self.f.get(table);
            for at in steps {
                self.f.vtable_step(at);
            }
            self.f.op(I::I32Load(mem(HEAP, 0, 2)));
            let p = self.f.ptr();
            self.f.call_indirect(vec![p], vec![p]);
            self.f.helper(Helper::TypeInfo(want));
            self.f.addr(I::I32Eq);
        }
        self.f.set(same);
        // The payload as `trait_value` stored it: the data itself, no
        // values, or a box of the target's layout.
        let vs = self.vals(target)?;
        let direct = vs == [self.f.ptr()] && one_ref_first(self.pool(), self.env(), target);
        let m = mem_of(self.pool(), self.env(), target)?;
        self.f.get(same);
        self.f.op(I::If(wasm_encoder::BlockType::Empty));
        self.ctl.push(super::Ctl::Plain);
        let ls: Vec<u32> = if direct {
            vec![data]
        } else {
            let ls: Vec<u32> = m.leaves.iter().map(|l| self.f.local(l.val)).collect();
            for (l, x) in m.leaves.iter().zip(&ls) {
                self.f.get(data);
                self.f.op(l.load(0));
                self.f.set(*x);
            }
            ls
        };
        self.new_variant(i, 1, &[Src::Locals(ls)])?;
        self.f.op(I::Else);
        self.new_variant(i, 0, &[])?;
        self.close();
        Ok(())
    }

    /// Widening a trait value to a supertrait's (trait.dyn.widen): the
    /// data unchanged, and the supertrait's vtable read through the parent
    /// addresses of the value's.
    fn widen(&mut self, i: u32, a: u32) -> StageResult<()> {
        let source = self.ty_of(a);
        let read = if self.is_dyn(source) {
            None
        } else {
            Some(self.read_dyn_value(a)?)
        };
        if let Some((target, ls, true)) = &read
            && self.has_result_retain(i)
        {
            // A loaded pair borrows unless ownership states a copy.
            // Lower that Retain before the supertrait vtable loads.
            self.because(hd_tir::own::Reason::Stored, |em| {
                em.retain_locals(ls, *target)
            })?;
            self.retained_before_result.insert(i);
        }
        let from = read.as_ref().map_or(source, |v| v.0);
        // ruled out: a trait-value coercion is to a trait value.
        let to = super::required(table_trait(self.input, self.ty(i)), "a trait value");
        // Checking widens only to a supertrait (trait.dyn.widen).
        let path = self.steps(from, to)?;
        if let Some((_, value, _)) = &read {
            self.f.get(value[0]);
            self.f.get(value[1]);
        } else {
            self.comp(a, 0)?;
            self.comp(a, 1)?;
        }
        for at in path {
            self.f.vtable_step(at);
        }
        // Widening a `&dyn`, a local reference, or a borrow of the trait
        // value one refers to, borrows as it does.
        let borrowed = !self.has_result_retain(i)
            && match &read {
                Some((_, _, loaded)) => *loaded || !self.counted(source),
                None => self.loans.contains(&a),
            };
        if borrowed {
            self.loans.insert(i);
        }
        self.store(i)
    }

    /// The loads from the vtable of a receiver of type `recv` to that of
    /// its trait `trait_` (itself or a supertrait), whose arguments lead
    /// `targs`: a call of a supertrait's method dispatches through the
    /// supertrait's vtable.
    pub(super) fn dyn_steps(
        &mut self,
        recv: Ty,
        trait_: hd_base::DefId,
        targs: hd_types::TyList,
    ) -> StageResult<Vec<u32>> {
        // Checking finds a trait value's methods in its trait and supertraits.
        self.steps(recv, called_trait(self.input, trait_, targs))
    }

    /// The loads from the vtable of trait value type `at` to its
    /// `Inspectable` one.
    fn inspectable_steps(&mut self, at: Ty) -> StageResult<Vec<u32>> {
        let sealed = self.env().decls().sealed();
        self.steps(at, (sealed.inspectable, hd_types::TyList::EMPTY))
    }

    /// Both lookup policies use the same ordered paths and slot offsets.
    /// cost: one iterative graph walk per distinct root in this module.
    pub(super) fn dyn_paths(&mut self, root: Ty) -> &DynPaths {
        let input = self.input;
        self.m
            .dyn_paths
            .entry(root)
            .or_insert_with(|| DynPaths::new(input.pool, input.env, input.collected, root))
    }

    /// The loads from the vtable of trait value type `at` to that of `to`,
    /// a trait it extends: each caller's checked operation names one.
    fn steps(&mut self, at: Ty, to: (hd_base::DefId, hd_types::TyList)) -> StageResult<Vec<u32>> {
        self.dyn_paths(at).path(to).ok_or_else(|| {
            hd_base::NotImplemented::bug(
                hd_base::Stage::Emit,
                "a trait value's trait does not extend the trait its operation names",
            )
        })
    }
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

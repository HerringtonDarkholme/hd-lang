//! Expose primitive operations' reference reads before ownership and inlining.
//! rustc's MIR `LowerIntrinsics` similarly makes three-way comparison a scalar
//! `BinOp::Cmp`. hd also has partial comparison and keeps its optional result.
//! Selection uses the language operation metadata and resolved builtin choice,
//! never a library item's name, path or identity.

use hd_base::{BuiltinOp, DefId, Hash128, NotImplemented, StableHasher, Stage, StageResult};
use hd_mono::ProgramEnv;
use hd_tir::ir::{
    Body, Callee, ChoiceKind, PrimOp, Providers, ReadMode, Tag, Topology, place, u32_of,
};
use hd_tir::own::{BatchInsert, insert_batch};
use hd_types::{InternPool, TyData};

/// Normalize resolved scalar comparisons in one body. Loads stay immediately
/// before the operation, after every argument's evaluation, in argument order.
/// Repeated uses of the same operand share its snapshot, as emission did.
///
/// Cost: O(rows + record words + K log K), with K at most two inserted reads
/// per operation. Two fixed scans and one existing batch splice; no retries,
/// callee-body walks or nesting recursion.
pub fn normalize(
    pool: &InternPool,
    env: &dyn ProgramEnv,
    body: &mut Body,
    hash: Hash128,
) -> StageResult<Hash128> {
    let changed = rewrite(
        pool,
        body,
        |callee| {
            selected_builtin(
                callee,
                |i, m| env.impl_method(i, m),
                |d| env.has_body(d),
                |d| env.builtin(d),
            )
        },
        |_, _| {},
    )
    .map_err(|e| NotImplemented::bug(Stage::Collect, e))?;
    if !changed {
        return Ok(hash);
    }
    let mut key = StableHasher::new("primitive-read-through-v1");
    key.hash(hash);
    Ok(key.finish())
}

/// Numeric comparison implementations are ordinary impl selections whose
/// selected, bodyless declaration carries the language operation metadata.
/// A hand-written body and unresolved or dynamic dispatch keep their calls.
fn selected_builtin(
    callee: &Callee,
    implementation: impl Fn(DefId, DefId) -> Option<DefId>,
    has_body: impl Fn(DefId) -> bool,
    builtin: impl Fn(DefId) -> Option<BuiltinOp>,
) -> Option<BuiltinOp> {
    let def = match *callee {
        Callee::TraitMethod {
            method,
            choice: (ChoiceKind::Builtin, _),
            ..
        } => method,
        Callee::TraitMethod {
            method,
            choice: (ChoiceKind::Impl, owner),
            ..
        } => implementation(DefId::from_raw(owner), method)?,
        Callee::Item { def, .. } => def,
        Callee::TraitMethod { .. } => return None,
    };
    (!has_body(def)).then(|| builtin(def)).flatten()
}

fn rewrite(
    pool: &InternPool,
    body: &mut Body,
    operation: impl Fn(&Callee) -> Option<BuiltinOp>,
    mut visit: impl FnMut(usize, usize),
) -> Result<bool, String> {
    let mut sites = Vec::new();
    // cost: one operation-metadata query per resolved builtin call.
    for i in 0..body.len() {
        visit(1, 0);
        if body.tags[i] != Tag::Call {
            continue;
        }
        let Some(callee) = body.callee(i) else {
            continue;
        };
        let op = match operation(&callee) {
            Some(BuiltinOp::Eq) => PrimOp::Eq,
            Some(BuiltinOp::Cmp) => PrimOp::Cmp,
            Some(BuiltinOp::PartialCmp) => PrimOp::PartialCmp,
            _ => continue,
        };
        let self_ty = match callee {
            Callee::TraitMethod { self_ty, .. } => self_ty,
            Callee::Item { .. } => {
                let Some(&first) = body.call_args(i).first() else {
                    return Err("a primitive comparison without its receiver".into());
                };
                let Some(ty) = body.value_ty(first) else {
                    return Err("a primitive comparison with an untyped receiver".into());
                };
                match pool.get(ty) {
                    TyData::Ref { inner, .. } => inner,
                    _ => ty,
                }
            }
        };
        if matches!(pool.get(self_ty), TyData::Prim(_)) {
            sites.push((i, op));
        }
    }
    if sites.is_empty() {
        return Ok(false);
    }
    let topo = Topology::new(body);
    let first = u32_of(body.len());
    let mut inserts = Vec::new();
    // cost: binary operations have two operands; duplicate snapshots are local
    // to this operation, so no alias table or cross-operation load motion.
    for (i, op) in sites {
        visit(1, 0);
        let &[left, right] = body.call_args(i) else {
            return Err("a primitive comparison without two operands".into());
        };
        if body.call_providers(i) != Providers::None {
            return Err("a primitive comparison with requirement providers".into());
        }
        let mut values = [left, right];
        for (k, arg) in [left, right].into_iter().enumerate() {
            visit(0, 1);
            if k == 1 && right == left {
                values[1] = values[0];
                continue;
            }
            let Some(ty) = body.value_ty(arg) else {
                return Err("a primitive comparison with an untyped operand".into());
            };
            let TyData::Ref {
                inner,
                mutable: false,
                ..
            } = pool.get(ty)
            else {
                continue;
            };
            let projected = body.push_record(&[place::ROOT_VALUE, arg, place::PROJ_DEREF]);
            values[k] = first + u32_of(inserts.len());
            inserts.push(BatchInsert {
                block: topo.blk[i],
                pos: topo.pos[i],
                tag: Tag::Read,
                data: [projected, ReadMode::Copy as u32],
                ty: inner,
                syn: body.syn[i],
            });
        }
        let args = body.push_record(&values);
        body.tags[i] = Tag::Prim;
        body.data[i] = [op as u32, args];
    }
    insert_batch(body, &topo, &inserts)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Proj, Ref, Root, TirBuilder, local_flags};
    use hd_types::{Prim, Ty, TyList};

    fn method(op: BuiltinOp) -> DefId {
        DefId::from_raw(u32::from(op as u8) + 1)
    }

    fn builtin(def: DefId) -> Option<BuiltinOp> {
        [
            BuiltinOp::Eq,
            BuiltinOp::Cmp,
            BuiltinOp::PartialCmp,
            BuiltinOp::Add,
        ]
        .into_iter()
        .find(|&op| method(op) == def)
    }

    fn operation(callee: &Callee) -> Option<BuiltinOp> {
        selected_builtin(
            callee,
            |owner, method| (owner.raw() == 42).then_some(method),
            |_| false,
            builtin,
        )
    }

    fn callee(op: BuiltinOp, self_ty: Ty, kind: ChoiceKind) -> Callee {
        Callee::TraitMethod {
            trait_: DefId::from_raw(100),
            method: method(op),
            self_ty,
            targs: TyList::EMPTY,
            choice: (kind, 0),
        }
    }

    #[test]
    fn a_selected_bodyless_impl_uses_its_own_operation_metadata() {
        let call = callee(BuiltinOp::Eq, Ty::I32, ChoiceKind::Impl);
        let declaration = DefId::from_raw(200);
        let resolve = |_, _| Some(declaration);
        let metadata = |def| (def == declaration).then_some(BuiltinOp::Eq);
        assert_eq!(
            selected_builtin(&call, resolve, |_| false, metadata),
            Some(BuiltinOp::Eq)
        );
        assert_eq!(selected_builtin(&call, resolve, |_| true, metadata), None);
        assert_eq!(
            selected_builtin(&call, |_, _| None, |_| false, metadata),
            None
        );
    }

    #[test]
    fn each_reference_reading_primitive_has_explicit_snapshots() -> Result<(), String> {
        let pool = InternPool::new();
        for ty in Prim::ALL
            .into_iter()
            .filter(|&p| p != Prim::String)
            .map(Ty::prim)
        {
            for (builtin_op, prim_op) in [
                (BuiltinOp::Eq, PrimOp::Eq),
                (BuiltinOp::Cmp, PrimOp::Cmp),
                (BuiltinOp::PartialCmp, PrimOp::PartialCmp),
            ] {
                if builtin_op == BuiltinOp::Cmp
                    && matches!(pool.get(ty), TyData::Prim(Prim::F32 | Prim::F64))
                {
                    continue;
                }
                for same in [false, true] {
                    let n = NodeIdx::NONE;
                    let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
                    let block = b.open_block();
                    let reference = pool.reference(ty, false, false);
                    let l = b.local(reference, Symbol::NONE, local_flags::PARAM, n);
                    let r = b.local(reference, Symbol::NONE, local_flags::PARAM, n);
                    let left = b.get(l, ReadMode::Copy, reference, n);
                    let right = if same {
                        left
                    } else {
                        b.get(r, ReadMode::Copy, reference, n)
                    };
                    b.call(
                        &callee(builtin_op, ty, ChoiceKind::Builtin),
                        &[left, right],
                        Providers::None,
                        Ty::BOOL,
                        n,
                    );
                    let root = b.close_block(block, None, Ty::VOID, n);
                    let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
                    assert!(rewrite(&pool, &mut body, operation, |_, _| {})?);
                    let at = body
                        .tags
                        .iter()
                        .position(|&t| t == Tag::Prim)
                        .ok_or("missing primitive")?;
                    assert_eq!(PrimOp::from_u32(body.data[at][0]), Some(prim_op));
                    let operands = body.record(body.data[at][1]);
                    assert_eq!(operands[0] == operands[1], same);
                    for &operand in operands {
                        let at = Ref(operand).as_inst().ok_or("missing read")?.0 as usize;
                        assert_eq!(body.tags[at], Tag::Read);
                        assert_eq!(body.data[at][1], ReadMode::Copy as u32);
                        assert_eq!(body.ty[at], ty);
                        let place = body.view(body.data[at][0]);
                        assert!(matches!(place.root, Root::Value(_)));
                        assert_eq!(place.steps(&body).collect::<Vec<_>>(), [Proj::Deref]);
                    }
                    assert_eq!(hd_tir::own::promote::read_only_params(&body, 3), 3);
                    assert!(!rewrite(&pool, &mut body, operation, |_, _| {})?);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn normalization_does_not_select_user_implementations_or_other_operations() -> Result<(), String>
    {
        let pool = InternPool::new();
        for (op, choice) in [
            (BuiltinOp::Eq, ChoiceKind::Impl),
            (BuiltinOp::Eq, ChoiceKind::Bound),
            (BuiltinOp::Add, ChoiceKind::Builtin),
        ] {
            let n = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let block = b.open_block();
            let one = b.const_value(Ty::I32, 1);
            b.call(
                &callee(op, Ty::I32, choice),
                &[one, one],
                Providers::None,
                Ty::BOOL,
                n,
            );
            let root = b.close_block(block, None, Ty::VOID, n);
            let mut body = b.finish(root, &[]).map_err(|e| format!("{e:?}"))?;
            assert!(!rewrite(&pool, &mut body, operation, |_, _| {})?);
            assert!(body.tags.contains(&Tag::Call));
        }
        Ok(())
    }

    #[test]
    fn normalization_has_one_census_and_one_batch_at_width_and_depth() -> Result<(), String> {
        let pool = InternPool::new();
        for (width, depth) in [(100, 20), (1_000, 20), (1_000, 1_000)] {
            let n = NodeIdx::NONE;
            let mut b = TirBuilder::new(DefId::from_raw(1), BodyKind::Fn);
            let blocks: Vec<_> = (0..depth).map(|_| b.open_block()).collect();
            let reference = pool.reference(Ty::prim(Prim::I64), false, false);
            let l = b.local(reference, Symbol::NONE, local_flags::PARAM, n);
            let r = b.local(reference, Symbol::NONE, local_flags::PARAM, n);
            for _ in 0..width {
                let left = b.get(l, ReadMode::Copy, reference, n);
                let right = b.get(r, ReadMode::Copy, reference, n);
                b.call(
                    &callee(BuiltinOp::Cmp, Ty::prim(Prim::I64), ChoiceKind::Builtin),
                    &[left, right],
                    Providers::None,
                    Ty::BOOL,
                    n,
                );
            }
            let mut root = None;
            for block in blocks.into_iter().rev() {
                root = Some(b.close_block(block, root, Ty::VOID, n));
            }
            let mut body = b
                .finish(root.ok_or("missing root")?, &[])
                .map_err(|e| format!("{e:?}"))?;
            let old_len = body.len();
            let (mut rows, mut operands) = (0, 0);
            assert!(rewrite(&pool, &mut body, operation, |r, o| {
                rows += r;
                operands += o;
            })?);
            assert_eq!(rows, old_len + width);
            assert_eq!(operands, 2 * width);
            assert_eq!(body.len(), old_len + 2 * width);
            assert_eq!(hd_tir::own::promote::read_only_params(&body, 3), 3);
        }
        Ok(())
    }
}

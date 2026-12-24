//! GHC case-of-case / LLVM switch-on-phi translation for a pure `TagMap`.
//! The one consumer and existing constructor producer proof keep each join
//! and incoming edge in one plan. Evaluations, lexical scopes and closes stay.
use super::{Site, charge, producer, value};
use hd_tir::ir::{
    Body, Coercion, IntrinsicOp, NONE, Ref, Tag, TagMap, Topology, Word, buckets, u32_of,
    use_counts,
};
use hd_types::Ty;

pub(super) fn run(
    b: &mut Body,
    copies: &dyn Fn(Ty) -> bool,
    no_drop: &dyn Fn(Ty) -> bool,
    target: hd_base::WasmTarget,
) -> bool {
    if !b.tags.iter().enumerate().any(|(i, &tag)| {
        charge(1);
        tag == Tag::Intrinsic && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::TagMap)
    }) {
        return false;
    }
    let n = b.len();
    charge(n);
    let topo = Topology::new(b);
    let uses = use_counts(b, 0..n, Word::uses_value, |_| charge(1));
    let (from, breaks) = buckets(n, |i| {
        charge(1);
        if b.tags[i] == Tag::Break {
            b.label_inst[b.data[i][0] as usize]
        } else {
            NONE
        }
    });
    let mut plans = Vec::new();
    for m in 0..n {
        charge(1);
        if b.tags[m] != Tag::Intrinsic
            || IntrinsicOp::from_u32(b.data[m][0]) != Some(IntrinsicOp::TagMap)
        {
            continue;
        }
        let record = b.data[m][1];
        let Some((source, _)) = TagMap::preview(b, record) else {
            continue;
        };
        let Some(s) = value(source, n) else {
            continue;
        };
        // Making the enum unused must run no user drop, including an enum's
        // own Drop independent of its fields. Unknown proof leaves it alone.
        if uses[s] != 1 || !copies(b.ty[s]) || !no_drop(b.ty[s]) {
            continue;
        }
        let Some(found) = producer(
            b,
            &topo,
            &uses,
            (&breaks, &from),
            copies,
            (s, m),
            &[],
            Some(0),
            &|_| 0,
        ) else {
            continue;
        };
        if found.exits.is_empty() {
            continue;
        }
        let bits: Option<Vec<u64>> = found
            .exits
            .iter()
            .map(|&(v, _, _, _)| {
                charge(1);
                crate::known_variant::mapped_bits(
                    b.ty[m],
                    TagMap::at_record(b, record, b.data[v as usize][0])?,
                    target,
                )
            })
            .collect();
        if let Some(bits) = bits {
            plans.push((m, source, found, bits));
        }
    }
    if plans.is_empty() {
        return false;
    }
    let identity = b.push_record(&[Coercion::Identity as u32, NONE]);
    for (m, source, found, bits) in plans {
        let ty = b.ty[m];
        let mut replacement = source;
        for ((_, site, _, _), bits) in found.exits.into_iter().zip(bits) {
            charge(1);
            let word = Ref::konst(u32_of(b.consts.len())).0;
            b.consts.push((ty, bits));
            match site {
                Site::Break(i) => b.data[i as usize][1] = word,
                Site::Tail(blk) => b.data[blk as usize][1] = word,
                Site::Root => replacement = word,
            }
        }
        for (join, _) in found.joins {
            charge(1);
            if b.ty[join as usize] != Ty::NEVER {
                b.ty[join as usize] = ty;
            }
        }
        for block in found.join_blocks {
            charge(1);
            if b.ty[block as usize] != Ty::NEVER {
                b.ty[block as usize] = ty;
            }
        }
        b.tags[m] = Tag::Coerce;
        b.data[m] = [replacement, identity];
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::{DefId, NodeIdx, Symbol};
    use hd_tir::ir::{BodyKind, Callee, Providers, ReadMode, TagTest, TirBuilder, local_flags};
    use hd_types::{AdtId, InternPool, Prim, TyData, TyList};

    fn joined(width: usize, depth: usize, extra_use: bool, between: bool) -> Body {
        let pool = InternPool::new();
        let enum_ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(933)),
            TyList::EMPTY,
        ));
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(934), BodyKind::Fn);
        let root = b.open_block();
        let input = b.local(Ty::prim(Prim::Usize), Symbol::NONE, local_flags::PARAM, at);
        let input = b.get(input, ReadMode::Copy, Ty::prim(Prim::Usize), at);
        let mut wrappers = Vec::new();
        for _ in 0..depth {
            wrappers.push((b.open_scope(), b.open_block()));
        }
        let scope = b.open_scope();
        let block = b.open_block();
        let label = u32_of(b.body().label_inst.len());
        b.body_mut().label_inst.push(NONE);
        let mut arms = Vec::new();
        for k in 0..width {
            let arm = b.open_block();
            let payload = b.call(
                &Callee::Item {
                    def: DefId::from_raw(935),
                    targs: TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::BOOL,
                at,
            );
            let fields = b.refs_record(&[payload]);
            let made = b.emit(Tag::NewVariant, u32_of(k % 2), fields, enum_ty, at);
            b.emit(Tag::Break, label, made.0, Ty::NEVER, at);
            arms.push(b.close_block(arm, None, Ty::NEVER, at));
        }
        let decision = b.open_block();
        let mut choices = Vec::new();
        for k in 0..width {
            let leaf = b.open_block();
            b.emit(Tag::ToArm, u32_of(k), NONE, Ty::NEVER, at);
            let leaf = b.close_block(leaf, None, Ty::NEVER, at);
            choices.extend([u32_of(k), leaf.0]);
        }
        let fallback = b.open_block();
        b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, at);
        let fallback = b.close_block(fallback, None, Ty::NEVER, at);
        choices.push(fallback.0);
        let choices = b.body_mut().push_record(&choices);
        b.emit(Tag::SwitchInt, input.0, choices, Ty::NEVER, at);
        let decision = b.close_block(decision, None, Ty::NEVER, at);
        let mut branches = vec![decision];
        branches.extend(arms);
        let branches = b.refs_record(&branches);
        b.emit(Tag::Match, input.0, branches, Ty::NEVER, at);
        let block = b.close_block(block, None, enum_ty, at);
        b.body_mut().label_inst[label as usize] = block.0;
        let mut result = b.close_scope(scope, block, enum_ty, at);
        for (scope, block) in wrappers.into_iter().rev() {
            let block = b.close_block(block, Some(result), enum_ty, at);
            result = b.close_scope(scope, block, enum_ty, at);
        }
        if extra_use {
            let identity = b.body_mut().push_record(&[Coercion::Identity as u32, NONE]);
            b.emit(Tag::Coerce, result.0, identity, enum_ty, at);
        }
        if between {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(936),
                    targs: TyList::EMPTY,
                },
                &[],
                Providers::None,
                Ty::VOID,
                at,
            );
        }
        let map = TagMap::Two {
            test: TagTest::Is(0),
            yes: u64::MAX - 6,
            no: 9,
        }
        .encode(b.body_mut(), result.0);
        let value = b.emit(
            Tag::Intrinsic,
            IntrinsicOp::TagMap as u32,
            map,
            Ty::prim(Prim::I8),
            at,
        );
        let root = b.close_block(root, Some(value), Ty::prim(Prim::I8), at);
        b.finish(root, &[]).expect("known-constructor mapping")
    }

    #[test]
    fn a_direct_payload_constructor_uses_wrapping_and_narrow_map_bits() {
        let pool = InternPool::new();
        let enum_ty = pool.intern_ty(&TyData::Adt(
            AdtId::Declared(DefId::from_raw(937)),
            TyList::EMPTY,
        ));
        let at = NodeIdx::NONE;
        let mut b = TirBuilder::new(DefId::from_raw(938), BodyKind::Fn);
        let root = b.open_block();
        let payload = b.const_value(Ty::BOOL, 1);
        let fields = b.refs_record(&[payload]);
        let made = b.emit(Tag::NewVariant, 1, fields, enum_ty, at);
        let record = TagMap::Line {
            c: u64::MAX,
            d: 258,
        }
        .encode(b.body_mut(), made.0);
        let mapped = b.emit(
            Tag::Intrinsic,
            IntrinsicOp::TagMap as u32,
            record,
            Ty::prim(Prim::U8),
            at,
        );
        let root = b.close_block(root, Some(mapped), Ty::prim(Prim::U8), at);
        let mut b = b.finish(root, &[]).expect("direct tag map");
        assert!(run(
            &mut b,
            &|_| true,
            &|_| true,
            hd_base::WasmTarget::Wasm32
        ));
        assert_eq!(b.tags[made.0 as usize], Tag::NewVariant);
        let value = b.data[mapped.0 as usize][0];
        assert_eq!(
            b.consts[(value & !Ref::CONST_BIT) as usize],
            (Ty::prim(Prim::U8), 1)
        );
    }

    #[test]
    fn payload_effects_and_lexical_nodes_stay_when_mapping_moves_to_edges() {
        let mut b = joined(2, 4, false, false);
        let operations: Vec<_> = b
            .tags
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t, Tag::Call | Tag::NewVariant))
            .map(|(i, t)| (i, *t, b.data[i], b.ty[i]))
            .collect();
        assert!(run(
            &mut b,
            &|_| true,
            &|_| true,
            hd_base::WasmTarget::Wasm32
        ));
        for (i, tag, data, ty) in operations {
            assert_eq!((b.tags[i], b.data[i], b.ty[i]), (tag, data, ty));
        }
        let values: Vec<_> = b
            .tags
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == Tag::Break)
            .map(|(i, _)| b.consts[(b.data[i][1] & !Ref::CONST_BIT) as usize].1)
            .collect();
        assert_eq!(values, [(-7i64).cast_unsigned(), 9]);
        assert!(
            !b.tags
                .iter()
                .enumerate()
                .any(|(i, &t)| t == Tag::Intrinsic && b.data[i][0] == IntrinsicOp::TagMap as u32)
        );
    }

    #[test]
    fn unknown_copy_counts_additional_use_and_effect_leave_mapping_alone() {
        for (extra, between, copies, no_drop) in [
            (false, false, false, true),
            (false, false, true, false),
            (true, false, true, true),
            (false, true, true, true),
        ] {
            let mut b = joined(2, 0, extra, between);
            let old = (
                b.tags.clone(),
                b.data.clone(),
                b.ty.clone(),
                b.extra.clone(),
                b.consts.clone(),
            );
            assert!(!run(
                &mut b,
                &|_| copies,
                &|_| no_drop,
                hd_base::WasmTarget::Wasm32
            ));
            assert_eq!((b.tags, b.data, b.ty, b.extra, b.consts), old);
        }
    }

    #[test]
    fn mapping_width_and_depth_are_linear_and_keep_each_payload_evaluation() {
        for depth in [false, true] {
            let mut measured = Vec::new();
            for n in [100, 1000] {
                let mut b = joined(
                    if depth { 2 } else { n },
                    if depth { n } else { 0 },
                    false,
                    false,
                );
                super::super::WORK.with(|w| w.set(0));
                assert!(run(
                    &mut b,
                    &|_| true,
                    &|_| true,
                    hd_base::WasmTarget::Wasm32
                ));
                let work = super::super::WORK.with(std::cell::Cell::get);
                println!("mapping depth={depth} n={n} nodes={} work={work}", b.len());
                let effects = b.tags.iter().filter(|&&t| t == Tag::Call).count();
                assert_eq!(effects, if depth { 2 } else { n });
                assert!(
                    work < 100 * b.len(),
                    "{n}: {work} work for {} nodes",
                    b.len()
                );
                measured.push(work);
            }
            assert!(measured[1] < 12 * measured[0], "{measured:?}");
        }
    }
}

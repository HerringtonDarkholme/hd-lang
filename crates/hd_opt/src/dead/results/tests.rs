use crate::dead::{WORK, run_plain as run};
use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Callee, Coercion, NONE, PrimOp, Providers, ReadMode, Tag, TirBuilder,
    local_flags,
};
use hd_types::{AdtId, InternPool, Prim, Ty, TyData, TyList};
const AT: NodeIdx = NodeIdx::NONE;

fn effect(b: &mut TirBuilder) {
    b.call(
        &Callee::Item {
            def: DefId::from_raw(950),
            targs: TyList::EMPTY,
        },
        &[],
        Providers::None,
        Ty::VOID,
        AT,
    );
}

/// Unknown calls in each arm remain. The enum is only an opaque value to DCE.
fn scopes(width: usize, depth: usize, used: bool, suite: bool, coerced: bool) -> (Body, u32) {
    let pool = InternPool::new();
    let ty = pool.intern_ty(&TyData::Adt(
        AdtId::Declared(DefId::from_raw(951)),
        TyList::EMPTY,
    ));
    let mut b = TirBuilder::new(DefId::from_raw(952), BodyKind::Fn);
    let root = b.open_block();
    let input = b.local(Ty::prim(Prim::Usize), Symbol::NONE, local_flags::PARAM, AT);
    let input = b.get(input, ReadMode::Copy, Ty::prim(Prim::Usize), AT);
    let mut wrappers = Vec::new();
    for _ in 0..depth {
        wrappers.push((b.open_scope(), b.open_block()));
    }
    let scope = b.open_scope();
    let block = b.open_block();
    if suite {
        let cleanup = b.open_block();
        effect(&mut b);
        let cleanup = b.close_block(cleanup, None, Ty::VOID, AT);
        b.defer(cleanup, AT);
    }
    let label = u32::try_from(b.body().label_inst.len()).unwrap();
    b.body_mut().label_inst.push(NONE);
    let mut arms = Vec::new();
    for k in 0..width {
        let arm = b.open_block();
        effect(&mut b);
        let payload = b.const_value(Ty::BOOL, (k % 2) as u64);
        let fields = b.refs_record(&[payload]);
        let made = b.emit(Tag::NewVariant, hd_tir::ir::u32_of(k % 2), fields, ty, AT);
        b.emit(Tag::Break, label, made.0, Ty::NEVER, AT);
        arms.push(b.close_block(arm, None, Ty::NEVER, AT));
    }
    let decision = b.open_block();
    let mut choices = Vec::new();
    for k in 0..width {
        let leaf = b.open_block();
        b.emit(Tag::ToArm, hd_tir::ir::u32_of(k), NONE, Ty::NEVER, AT);
        let leaf = b.close_block(leaf, None, Ty::NEVER, AT);
        choices.extend([hd_tir::ir::u32_of(k), leaf.0]);
    }
    let fallback = b.open_block();
    b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, AT);
    let fallback = b.close_block(fallback, None, Ty::NEVER, AT);
    choices.push(fallback.0);
    let choices = b.body_mut().push_record(&choices);
    b.emit(Tag::SwitchInt, input.0, choices, Ty::NEVER, AT);
    let decision = b.close_block(decision, None, Ty::NEVER, AT);
    let mut branches = vec![decision];
    branches.extend(arms);
    let branches = b.refs_record(&branches);
    b.emit(Tag::Match, input.0, branches, Ty::NEVER, AT);
    let block = b.close_block(block, None, ty, AT);
    b.body_mut().label_inst[label as usize] = block.0;
    let mut value = b.close_scope(scope, block, ty, AT);
    for (scope, block) in wrappers.into_iter().rev() {
        let block = b.close_block(block, Some(value), ty, AT);
        value = b.close_scope(scope, block, ty, AT);
    }
    if coerced {
        let identity = b.body_mut().push_record(&[Coercion::Identity as u32, NONE]);
        b.emit(Tag::Coerce, value.0, identity, ty, AT);
    }
    let result = value.0;
    let root = b.close_block(
        root,
        used.then_some(value),
        if used { ty } else { Ty::VOID },
        AT,
    );
    // ruled out: this generated valid-IR fixture must finish; a builder error fails the test.
    (b.finish(root, &[]).expect("effectful value scopes"), result)
}

#[test]
fn unused_values_go_but_every_arm_effect_suite_and_control_edge_stays() {
    for suite in [false, true] {
        let (mut b, scope) = scopes(2, 0, false, suite, false);
        let calls: Vec<_> = b
            .tags
            .iter()
            .enumerate()
            .filter(|(_, t)| **t == Tag::Call)
            .map(|(i, _)| (i, b.data[i]))
            .collect();
        let cleanup = b.data[scope as usize][1];
        assert!(run(&mut b, &|_, _| false, &|_| false));
        assert_eq!(b.ty[scope as usize], Ty::VOID);
        assert_eq!(b.data[scope as usize][1], cleanup);
        assert_eq!(
            b.tags.iter().filter(|&&t| t == Tag::Call).count(),
            2 + usize::from(suite)
        );
        for (i, data) in calls {
            assert_eq!((b.tags[i], b.data[i]), (Tag::Call, data));
        }
        assert!(!b.tags.contains(&Tag::NewVariant));
        for (i, &tag) in b.tags.iter().enumerate() {
            if tag == Tag::Break {
                assert_eq!(b.data[i][1], NONE);
            }
        }
        assert!(hd_tir::ir::verify_checked(&b).is_empty());
    }
}

#[test]
fn dropping_a_dead_carrier_exposes_the_join_in_the_same_worklist() {
    let (mut b, scope) = scopes(2, 4, false, false, true);
    assert!(run(&mut b, &|_, _| false, &|_| false));
    assert_eq!(b.ty[scope as usize], Ty::VOID);
    assert!(!b.tags.contains(&Tag::NewVariant));
    assert_eq!(b.tags.iter().filter(|&&t| t == Tag::Call).count(), 2);
    assert!(hd_tir::ir::verify_checked(&b).is_empty());
}

#[test]
fn used_root_results_and_values_with_possible_drops_stay_demanded() {
    for (used, drops) in [(true, false), (false, true)] {
        let (mut b, scope) = scopes(2, 2, used, false, false);
        let ty = b.ty[scope as usize];
        run(&mut b, &|_, _| false, &|_| drops);
        assert_eq!(b.ty[scope as usize], ty);
        assert_eq!(b.tags.iter().filter(|&&t| t == Tag::NewVariant).count(), 2);
        assert!(hd_tir::ir::verify_checked(&b).is_empty());
    }
}

fn branch(as_match: bool, used: bool) -> (Body, u32, Vec<u32>) {
    let mut b = TirBuilder::new(DefId::from_raw(953), BodyKind::Fn);
    let root = b.open_block();
    let ty = if as_match {
        Ty::prim(Prim::Usize)
    } else {
        Ty::BOOL
    };
    let local = b.local(ty, Symbol::NONE, local_flags::PARAM, AT);
    let input = b.get(local, ReadMode::Copy, ty, AT);
    let mut arms = Vec::new();
    for n in [7, 9] {
        let arm = b.open_block();
        effect(&mut b);
        let value = b.const_value(Ty::I32, n);
        arms.push(b.close_block(arm, Some(value), Ty::I32, AT));
    }
    let owned: Vec<u32> = arms.iter().map(|r| r.0).collect();
    let op = if as_match {
        let decision = b.open_block();
        let mut choices = Vec::new();
        for k in 0..2 {
            let leaf = b.open_block();
            b.emit(Tag::ToArm, k, NONE, Ty::NEVER, AT);
            let leaf = b.close_block(leaf, None, Ty::NEVER, AT);
            choices.extend([k, leaf.0]);
        }
        let fallback = b.open_block();
        b.emit(Tag::Unreachable, NONE, NONE, Ty::NEVER, AT);
        let fallback = b.close_block(fallback, None, Ty::NEVER, AT);
        choices.push(fallback.0);
        let choices = b.body_mut().push_record(&choices);
        b.emit(Tag::SwitchInt, input.0, choices, Ty::NEVER, AT);
        let decision = b.close_block(decision, None, Ty::NEVER, AT);
        let mut all = vec![decision];
        all.extend(arms);
        let all = b.refs_record(&all);
        b.emit(Tag::Match, input.0, all, Ty::I32, AT)
    } else {
        let arms = b.refs_record(&arms);
        b.emit(Tag::If, input.0, arms, Ty::I32, AT)
    };
    let root = b.close_block(
        root,
        used.then_some(op),
        if used { Ty::I32 } else { Ty::VOID },
        AT,
    );
    // ruled out: this generated valid-IR fixture must finish; a builder error fails the test.
    (b.finish(root, &[]).expect("branch value"), op.0, owned)
}

#[test]
fn conditional_and_match_neighbours_keep_selected_effects_and_decision() {
    for as_match in [false, true] {
        for used in [false, true] {
            let (mut b, op, arms) = branch(as_match, used);
            let decisions: Vec<_> = b
                .tags
                .iter()
                .enumerate()
                .filter(|(_, t)| matches!(t, Tag::SwitchInt | Tag::ToArm))
                .map(|(i, t)| (i, *t, b.data[i]))
                .collect();
            run(&mut b, &|_, _| false, &|_| false);
            assert_eq!(b.ty[op as usize], if used { Ty::I32 } else { Ty::VOID });
            for arm in arms {
                assert_eq!(b.ty[arm as usize], if used { Ty::I32 } else { Ty::VOID });
                if !used {
                    assert_eq!(b.data[arm as usize][1], NONE);
                }
            }
            for (i, tag, data) in decisions {
                assert_eq!((b.tags[i], b.data[i]), (tag, data));
            }
            assert_eq!(b.tags.iter().filter(|&&t| t == Tag::Call).count(), 2);
            assert!(hd_tir::ir::verify_checked(&b).is_empty());
        }
    }
}

#[test]
fn a_loan_is_a_demand_even_when_it_is_not_a_counted_value_use() {
    let pool = InternPool::new();
    let ty = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        mutable: false,
        counted: false,
    });
    let mut b = TirBuilder::new(DefId::from_raw(954), BodyKind::Fn);
    let root = b.open_block();
    let arg = b.local(ty, Symbol::NONE, local_flags::PARAM, AT);
    let scope = b.open_scope();
    let block = b.open_block();
    effect(&mut b);
    let value = b.get(arg, ReadMode::Copy, ty, AT);
    let block = b.close_block(block, Some(value), ty, AT);
    let value = b.close_scope(scope, block, ty, AT);
    let loan = b.emit(Tag::LoanBegin, value.0, 0, Ty::VOID, AT);
    b.emit(Tag::LoanClose, loan.0, NONE, Ty::VOID, AT);
    let root = b.close_block(root, None, Ty::VOID, AT);
    // ruled out: this generated valid-IR fixture must finish; a builder error fails the test.
    let mut b = b.finish(root, &[]).expect("loaned scope value");
    run(&mut b, &|_, _| false, &|_| false);
    assert_eq!(b.ty[value.0 as usize], ty);
    assert_eq!(b.tags[loan.0 as usize], Tag::LoanBegin);
}

#[test]
fn unused_join_values_do_not_delete_checked_arithmetic_computations() {
    let mut b = TirBuilder::new(DefId::from_raw(955), BodyKind::Fn);
    let root = b.open_block();
    let arg = b.local(Ty::I32, Symbol::NONE, local_flags::PARAM, AT);
    let scope = b.open_scope();
    let block = b.open_block();
    let arg = b.get(arg, ReadMode::Copy, Ty::I32, AT);
    let max = b.const_value(Ty::I32, i32::MAX as u64);
    let add = b.prim(PrimOp::Add as u32, &[arg, max], Ty::I32, AT);
    let block = b.close_block(block, Some(add), Ty::I32, AT);
    let value = b.close_scope(scope, block, Ty::I32, AT);
    let root = b.close_block(root, None, Ty::VOID, AT);
    // ruled out: this generated valid-IR fixture must finish; a builder error fails the test.
    let mut b = b.finish(root, &[]).expect("checked arithmetic scope");
    let data = b.data[add.0 as usize];
    assert!(run(&mut b, &|_, _| false, &|_| false));
    assert_eq!(b.ty[value.0 as usize], Ty::VOID);
    assert_eq!(
        (b.tags[add.0 as usize], b.data[add.0 as usize]),
        (Tag::Prim, data)
    );
}

#[test]
fn discarded_join_work_is_linear_in_width_and_forwarding_depth() {
    for depth in [false, true] {
        let mut counts = Vec::new();
        for n in [100, 1000] {
            let (mut b, _) = scopes(
                if depth { 2 } else { n },
                if depth { n } else { 0 },
                false,
                false,
                false,
            );
            WORK.with(|w| w.set(0));
            assert!(run(&mut b, &|_, _| false, &|_| false));
            let work = WORK.with(std::cell::Cell::get);
            println!("dead phi depth={depth} n={n} nodes={} work={work}", b.len());
            assert_eq!(
                b.tags.iter().filter(|&&t| t == Tag::Call).count(),
                if depth { 2 } else { n }
            );
            assert!(!b.tags.contains(&Tag::NewVariant));
            assert!(work < 100 * b.len(), "{n} {work}");
            assert!(hd_tir::ir::verify_checked(&b).is_empty());
            counts.push(work);
        }
        assert!(counts[1] < 12 * counts[0], "{counts:?}");
    }
}

#[test]
fn discarded_no_drop_value_keeps_a_runtime_checked_access() {
    use hd_tir::ir::{Place, PlaceRoot, Proj};
    for checked in [false, true] {
        let pool = InternPool::new();
        let pointer = pool.intern_ty(&TyData::Ref {
            inner: Ty::I32,
            mutable: true,
            counted: checked,
        });
        let mut b = TirBuilder::new(DefId::from_raw(970), BodyKind::Fn);
        let root = b.open_block();
        let local = b.local(pointer, Symbol::NONE, local_flags::PARAM, AT);
        let scope = b.open_scope();
        let block = b.open_block();
        let place = b.place(&Place {
            root: PlaceRoot::Local(local),
            proj: vec![Proj::Deref],
        });
        let read = b.emit(Tag::Read, place, ReadMode::Copy as u32, Ty::I32, AT);
        let block = b.close_block(block, Some(read), Ty::I32, AT);
        let scope = b.close_scope(scope, block, Ty::I32, AT);
        let root = b.close_block(root, None, Ty::VOID, AT);
        // ruled out: a builder error is a failure of this generated valid-IR fixture.
        let mut b = b.finish(root, &[]).expect("checked no-Drop access fixture");
        assert!(crate::dead::run(
            &mut b,
            &|_, _| false,
            &|_| false,
            &|_, i| checked && i == read.0 as usize
        ));
        assert_eq!(b.ty[scope.0 as usize], Ty::VOID);
        if checked {
            assert_eq!(b.tags[scope.0 as usize], Tag::Scope);
            assert_eq!(b.tags[read.0 as usize], Tag::Read);
            assert!(b.record(b.data[block.0 as usize][0]).contains(&read.0));
        } else {
            // A proven local access remains removable with its inert owner.
            assert_eq!(b.tags[scope.0 as usize], Tag::Block);
            assert!(b.record(b.data[scope.0 as usize][0]).is_empty());
        }
        assert!(hd_tir::ir::verify_checked(&b).is_empty());
    }
}

#[test]
fn counted_join_demand_is_independent_of_user_drop() {
    let (mut b, scope) = scopes(2, 0, false, false, false);
    let original = b.ty[scope as usize];
    crate::dead::run(&mut b, &|_, _| false, &|_| false, &|_, i| {
        i == scope as usize
    });
    assert_eq!(b.ty[scope as usize], original);
    assert_eq!(b.tags[scope as usize], Tag::Scope);
    assert!(hd_tir::ir::verify_checked(&b).is_empty());
}

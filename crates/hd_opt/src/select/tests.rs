use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{Body, BodyKind, PrimOp, Ref, Tag, TirBuilder, local_flags, verify};
use hd_types::Ty;

use super::{WORK, run};

const N: NodeIdx = NodeIdx::from_raw(1);

/// `k` statements `if c: n = n op 1` over one `i32` local `n` and one
/// `bool` parameter `c`, then `n`.
fn updates(k: usize, op: PrimOp) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let c = b.local(
        Ty::BOOL,
        Symbol::from_raw(0),
        local_flags::READ | local_flags::PARAM,
        N,
    );
    let n = b.local(
        Ty::I32,
        Symbol::from_raw(1),
        local_flags::READ | local_flags::ASSIGNED | local_flags::MUTATED,
        N,
    );
    let root = b.open_block();
    let zero = b.const_value(Ty::I32, 0);
    b.set(n, zero, N);
    for _ in 0..k {
        let test = b.get(c, Ty::BOOL, N);
        let arm = b.open_block();
        let old = b.get(n, Ty::I32, N);
        let one = b.const_value(Ty::I32, 1);
        let new = b.prim(op as u32, &[old, one], Ty::I32, N);
        b.set(n, new, N);
        let arm = b.close_block(arm, None, Ty::VOID, N);
        let arms = b.refs_record(&[arm]);
        b.emit(Tag::If, test.0, arms, Ty::VOID, N);
    }
    let value = b.get(n, Ty::I32, N);
    let root = b.close_block(root, Some(value), Ty::I32, N);
    // ruled out: every local is stored before it is read, in one block.
    b.finish(root, &[]).expect("the updates verify")
}

fn selects(b: &Body) -> usize {
    (0..b.len())
        .filter(|&i| b.tags[i] == Tag::Prim && b.data[i][0] == PrimOp::Select as u32)
        .count()
}

fn work_of(k: usize) -> (usize, Body) {
    let mut body = updates(k, PrimOp::Add);
    WORK.with(|w| w.set(0));
    assert_eq!(run(&mut body, true), Ok(true));
    (WORK.with(std::cell::Cell::get), body)
}

#[test]
fn every_update_becomes_a_select_and_the_work_is_linear() {
    let (small, body) = work_of(100);
    let (large, _) = work_of(1000);
    assert_eq!(body.tags.iter().filter(|&&t| t == Tag::If).count(), 0);
    assert_eq!(selects(&body), 100);
    assert_eq!(verify(&body), []);
    // Each update's operand is its select, whose identity is a 0.
    for i in (0..body.len()).filter(|&i| body.tags[i] == Tag::Prim) {
        if body.data[i][0] == PrimOp::Add as u32 {
            let rhs = body.record(body.data[i][1])[1];
            assert_eq!(body.data[rhs as usize][0], PrimOp::Select as u32);
            let zero = body.record(body.data[rhs as usize][1])[2];
            assert_eq!(body.consts[(zero & !Ref::CONST_BIT) as usize], (Ty::I32, 0));
        }
    }
    // Ten times the body, ten times the work, within rounding.
    assert!(
        small > 0 && large <= 11 * small,
        "work {small} then {large}"
    );
    assert!(large >= 9 * small, "work {small} then {large}");
}

/// Where overflow is checked, a checked `+` keeps its branch: its check
/// would run on every iteration. A `|` checks nothing, so it still goes.
#[test]
fn a_checked_add_keeps_its_branch_and_an_or_does_not() {
    let mut add = updates(3, PrimOp::Add);
    assert_eq!(run(&mut add, false), Ok(false));
    assert_eq!(add.tags.iter().filter(|&&t| t == Tag::If).count(), 3);
    let mut or = updates(3, PrimOp::BitOr);
    assert_eq!(run(&mut or, false), Ok(true));
    assert_eq!(or.tags.iter().filter(|&&t| t == Tag::If).count(), 0);
    assert_eq!(selects(&or), 3);
    assert_eq!(verify(&or), []);
}

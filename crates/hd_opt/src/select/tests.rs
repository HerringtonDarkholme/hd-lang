use hd_base::{DefId, NodeIdx, Symbol};
use hd_tir::ir::{
    Body, BodyKind, Coercion, NONE, PrimOp, Ref, Tag, TirBuilder, local_flags, verify,
};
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
        let test = b.get(c, hd_tir::ir::ReadMode::Copy, Ty::BOOL, N);
        let arm = b.open_block();
        let old = b.get(n, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let one = b.const_value(Ty::I32, 1);
        let new = b.prim(op as u32, &[old, one], Ty::I32, N);
        b.set(n, new, N);
        let arm = b.close_block(arm, None, Ty::VOID, N);
        let arms = b.refs_record(&[arm]);
        b.emit(Tag::If, test.0, arms, Ty::VOID, N);
    }
    let value = b.get(n, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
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
    assert_eq!(run(&mut body, true, hd_base::WasmTarget::Wasm32), Ok(true));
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
    assert_eq!(run(&mut add, false, hd_base::WasmTarget::Wasm32), Ok(false));
    assert_eq!(add.tags.iter().filter(|&&t| t == Tag::If).count(), 3);
    let mut or = updates(3, PrimOp::BitOr);
    assert_eq!(run(&mut or, false, hd_base::WasmTarget::Wasm32), Ok(true));
    assert_eq!(or.tags.iter().filter(|&&t| t == Tag::If).count(), 0);
    assert_eq!(selects(&or), 3);
    assert_eq!(verify(&or), []);
}

/// `k` statements `n = n || m op 1` over a `bool` local `n` and an `i32`
/// parameter `m`, then `n`.
fn ors(k: usize, op: PrimOp) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let m = b.local(
        Ty::I32,
        Symbol::from_raw(0),
        local_flags::READ | local_flags::PARAM,
        N,
    );
    let n = b.local(
        Ty::BOOL,
        Symbol::from_raw(1),
        local_flags::READ | local_flags::ASSIGNED | local_flags::MUTATED,
        N,
    );
    let root = b.open_block();
    let no = b.const_value(Ty::BOOL, 0);
    b.set(n, no, N);
    for _ in 0..k {
        let left = b.get(n, hd_tir::ir::ReadMode::Copy, Ty::BOOL, N);
        let rhs = b.open_block();
        let value = b.get(m, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let one = b.const_value(Ty::I32, 1);
        let ty = if op == PrimOp::Div { Ty::I32 } else { Ty::BOOL };
        let mut test = b.prim(op as u32, &[value, one], ty, N);
        if op == PrimOp::Div {
            test = b.prim(PrimOp::Gt as u32, &[test, one], Ty::BOOL, N);
        }
        let rhs = b.close_block(rhs, Some(test), Ty::BOOL, N);
        let or = b.emit(Tag::Or, left.0, rhs.0, Ty::BOOL, N);
        b.set(n, or, N);
    }
    let value = b.get(n, hd_tir::ir::ReadMode::Copy, Ty::BOOL, N);
    let root = b.close_block(root, Some(value), Ty::BOOL, N);
    // ruled out: every local is stored before it is read, in one block.
    b.finish(root, &[]).expect("the ors verify")
}

/// Each `||` whose right side only reads and compares runs eagerly, in
/// work linear in the body; one whose right side divides, which may
/// trap, keeps its branch.
#[test]
fn a_safe_right_side_runs_eagerly_in_linear_work() {
    let work = |k: usize| {
        let mut body = ors(k, PrimOp::Gt);
        WORK.with(|w| w.set(0));
        assert_eq!(run(&mut body, true, hd_base::WasmTarget::Wasm32), Ok(true));
        assert_eq!(body.tags.iter().filter(|&&t| t == Tag::Or).count(), 0);
        let eager = (0..body.len())
            .filter(|&i| body.tags[i] == Tag::Prim && body.data[i][0] == PrimOp::Or as u32)
            .count();
        assert_eq!(eager, k);
        assert_eq!(verify(&body), []);
        WORK.with(std::cell::Cell::get)
    };
    let (small, large) = (work(100), work(1000));
    assert!(
        small > 0 && large <= 11 * small && large >= 9 * small,
        "work {small} then {large}"
    );
    let mut divided = ors(3, PrimOp::Div);
    assert_eq!(
        run(&mut divided, true, hd_base::WasmTarget::Wasm32),
        Ok(false)
    );
    assert_eq!(divided.tags.iter().filter(|&&t| t == Tag::Or).count(), 3);
}

/// `k` statements `n = if c: p else: t` over a `bool` parameter `c`, an
/// `i32` parameter `p` that the checker reads under an identity coercion
/// (the `If`'s least-common-type slot), and `i32` locals `t` and `n`,
/// then `n`.
fn coerced_values(k: usize) -> Body {
    let mut b = TirBuilder::new(DefId::from_raw(3), BodyKind::Fn);
    let c = b.local(
        Ty::BOOL,
        Symbol::from_raw(0),
        local_flags::READ | local_flags::PARAM,
        N,
    );
    let p = b.local(
        Ty::I32,
        Symbol::from_raw(1),
        local_flags::READ | local_flags::PARAM,
        N,
    );
    let t = b.local(
        Ty::I32,
        Symbol::from_raw(2),
        local_flags::READ | local_flags::ASSIGNED,
        N,
    );
    let n = b.local(
        Ty::I32,
        Symbol::from_raw(3),
        local_flags::READ | local_flags::ASSIGNED | local_flags::MUTATED,
        N,
    );
    let root = b.open_block();
    let seven = b.const_value(Ty::I32, 7);
    b.set(t, seven, N);
    b.set(n, seven, N);
    for _ in 0..k {
        let test = b.get(c, hd_tir::ir::ReadMode::Copy, Ty::BOOL, N);
        let then = b.open_block();
        let read = b.get(p, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let same = b.coerce(Coercion::Identity, NONE, read, Ty::I32, N);
        let then = b.close_block(then, Some(same), Ty::I32, N);
        let otherwise = b.open_block();
        let other = b.get(t, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
        let otherwise = b.close_block(otherwise, Some(other), Ty::I32, N);
        let arms = b.refs_record(&[then, otherwise]);
        let value = b.emit(Tag::If, test.0, arms, Ty::I32, N);
        b.set(n, value, N);
    }
    let value = b.get(n, hd_tir::ir::ReadMode::Copy, Ty::I32, N);
    let root = b.close_block(root, Some(value), Ty::I32, N);
    // ruled out: every local is stored before it is read, in one block.
    b.finish(root, &[]).expect("the coerced values verify")
}

/// An arm that reads a local under an identity coercion still only
/// reads: each two-way value becomes a select, in work linear in the
/// body, in either profile.
#[test]
fn an_identity_coerced_read_is_a_select_arm() {
    let work = |k: usize| {
        let mut body = coerced_values(k);
        WORK.with(|w| w.set(0));
        assert_eq!(run(&mut body, false, hd_base::WasmTarget::Wasm32), Ok(true));
        (WORK.with(std::cell::Cell::get), body)
    };
    let (small, body) = work(100);
    let (large, _) = work(1000);
    assert_eq!(body.tags.iter().filter(|&&t| t == Tag::If).count(), 0);
    assert_eq!(selects(&body), 100);
    assert_eq!(verify(&body), []);
    assert!(
        small > 0 && large <= 11 * small,
        "work {small} then {large}"
    );
    assert!(large >= 9 * small, "work {small} then {large}");
}

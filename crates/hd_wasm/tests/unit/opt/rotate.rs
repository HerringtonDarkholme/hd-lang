use super::bounds::tests::node;
use hd_wasm::testing::module::{Func, Ins, Module, Val};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::rotate_guard;
use wasm_encoder::BlockType::Empty;

// Count visits except when the incremented index equals the argument.
// At that point branch to the loop (continue) or the outer block (break).
fn counted(start: I, limit: i32, target: u32) -> Func {
    use I::*;
    let mut f = Module::default().func("scan", vec![Val::I32], vec![Val::I32]);
    f.locals = vec![Val::I32; 2];
    for op in [
        start,
        LocalSet(1),
        Block(Empty),
        Loop(Empty),
        Block(Empty),
        LocalGet(1),
        I32Const(limit),
        I32GeU,
        BrIf(2),
        LocalGet(1),
        I32Const(1),
        I32Add,
        LocalTee(1),
        LocalGet(0),
        I32Eq,
        BrIf(target),
        LocalGet(2),
        I32Const(1),
        I32Add,
        LocalSet(2),
        End,
        I32Const(42),
        Br(0),
        End,
        End,
        LocalGet(2),
    ] {
        f.op(op);
    }
    f
}

#[test]
fn continue_tests_the_last_step_and_break_still_exits() {
    for target in [1, 2] {
        let mut f = counted(I::I32Const(0), 5, target);
        f.origins = Some(vec![Some(1); f.body.len()]);
        let mut fast = f.clone();
        assert!(rotate_guard(&mut fast, &mut || {}));
        assert_eq!(fast.origins.as_ref().map(Vec::len), Some(fast.body.len()));
        assert!(!fast.body.iter().any(|i| matches!(i, Ins::Op(I::I32GeU))));
        node(f, fast, "const cases = [[0],[1],[3],[5],[6]];");
    }
}

#[test]
fn keep_unproven_entries_and_outer_loops() {
    use I::*;
    let mut nested = counted(I32Const(0), 5, 1);
    nested.body.splice(9..9, [Loop(Empty), End].map(Ins::Op));
    let mut mixed = counted(I32Const(0), 5, 1);
    mixed.body.splice(9..9, [LocalGet(0), BrIf(2)].map(Ins::Op));
    let mut overwritten = counted(I32Const(0), 5, 1);
    overwritten
        .body
        .splice(2..2, [LocalGet(0), LocalSet(1)].map(Ins::Op));
    for mut f in [
        nested,
        mixed,
        overwritten,
        counted(I32Const(1), 5, 1),
        counted(LocalGet(0), 5, 1),
    ] {
        assert!(!rotate_guard(&mut f, &mut || {}));
    }
    let mut zero = counted(I32Const(0), 0, 1);
    assert!(!rotate_guard(&mut zero, &mut || {}));
    node(
        zero.clone(),
        zero,
        "if (b(0) !== 0) throw Error('ran zero-trip body'); const cases = [[0],[1]];",
    );
}

#[test]
fn disjoint_headers_and_preceding_setups_are_linear() {
    for count in [1, 64, 1024] {
        let mut f = counted(I::I32Const(0), 9, 1);
        f.body.pop();
        f.body.splice(
            2..2,
            [I::LocalGet(0), I::LocalSet(2)].map(Ins::Op).repeat(32),
        );
        f.body = f.body.repeat(count);
        f.op(I::LocalGet(2));
        let n = f.body.len();
        let mut visits = 0;
        assert!(rotate_guard(&mut f, &mut || visits += 1));
        assert!(visits <= 5 * n);
        assert_eq!(
            f.body
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::I32LtU)))
                .count(),
            count
        );
    }
}

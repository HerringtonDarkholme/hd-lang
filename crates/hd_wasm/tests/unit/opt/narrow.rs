use super::bounds::tests::node;
use hd_wasm::testing::module::{Func, HEAP, Ins, Module, Val, mem};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::{Arity, locals};

// Return both the comparison and the stored value. The destination may
// alias the source, be disjoint or trap.
fn update(wide: bool, delta: i32, op: I, target: i32, cmp: I) -> Func {
    use I::*;
    let mut f = Module::default().func("scan", vec![Val::I32; 2], vec![Val::I32; 2]);
    f.locals.push(Val::I32);
    let m = mem(HEAP, 0, 0);
    let (load, store, mask) = if wide {
        (I32Load16U(m), I32Store16(m), 65535)
    } else {
        (I32Load8U(m), I32Store8(m), 255)
    };
    for i in [
        I32Const(0),
        LocalGet(0),
        store,
        LocalGet(1),
        I32Const(0),
        load,
        I32Const(delta),
        op,
        I32Const(mask),
        I32And,
        LocalTee(2),
        store,
        LocalGet(2),
        I32Const(target),
        cmp,
        LocalGet(1),
        load,
    ] {
        f.op(i);
    }
    f
}

fn optimized(f: &Func, folds: bool) -> Func {
    let mut fast = f.clone();
    fast.origins = Some(vec![Some(1); fast.body.len()]);
    locals(&mut fast, &Arity::new());
    assert_eq!(fast.origins.as_ref().map(Vec::len), Some(fast.body.len()));
    assert_eq!(
        !fast.body.iter().any(|i| matches!(i, Ins::Op(I::I32And))),
        folds
    );
    fast
}

#[test]
fn compare_before_wrapping_and_storing() {
    use I::*;
    let mut branch = update(false, 1, I32Sub, 0, I32Ne);
    branch.body.splice(
        13..15,
        [
            If(wasm_encoder::BlockType::Result(wasm_encoder::ValType::I32)),
            I32Const(17),
            Else,
            I32Const(29),
            End,
        ]
        .map(Ins::Op),
    );
    for f in [
        branch,
        update(false, 1, I32Add, 1, I32Ne),
        update(false, 7, I32Sub, 251, I32Eq),
        update(true, -3, I32Add, 65535, I32Eq),
        update(true, i32::MIN, I32Sub, 0, I32Ne),
    ] {
        let fast = optimized(&f, true);
        node(
            f,
            fast,
            "const cases = [0,2].flatMap(p => Array.from({length:65536}, (_,x) => [x,p])).concat([[1,-1]]);",
        );
    }
}

#[test]
fn retain_mask_for_other_observers_and_ordered_comparisons() {
    use I::*;
    let mut observed = update(false, 1, I32Add, 2, I32Eq);
    observed.op(LocalGet(2));
    observed.op(I32Add);
    for f in [observed, update(false, 1, I32Add, 2, I32LtU)] {
        let fast = optimized(&f, false);
        node(f, fast, "const cases = [[255,0],[1,2],[0,-1]];");
    }
}

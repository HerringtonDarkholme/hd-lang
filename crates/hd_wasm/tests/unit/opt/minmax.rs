use super::bounds::tests::node;
use hd_wasm::testing::module::{Func, Ins, Module, Val};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::loop_minmax;
use wasm_encoder::BlockType::Empty;

fn winner(cmp: I) -> Func {
    let ty = match cmp {
        I::F32Lt => Val::F32,
        I::I64GtU => Val::I64,
        _ => Val::I32,
    };
    let mut f =
        Module::default().func("scan", vec![ty, ty, Val::I32, Val::I32], vec![ty, Val::I32]);
    for op in [
        I::Loop(Empty),
        I::LocalGet(0),
        I::LocalGet(1),
        cmp,
        I::If(Empty),
        I::LocalGet(0),
        I::LocalSet(1),
        I::LocalGet(2),
        I::LocalSet(3),
        I::End,
        I::End,
        I::LocalGet(1),
        I::LocalGet(3),
    ] {
        f.op(op);
    }
    f
}

#[test]
fn strict_min_keeps_first_index_even_with_tee() {
    let mut f = winner(I::I32LtS);
    f.body.insert(2, Ins::Op(I::LocalTee(0)));
    f.origins = Some(vec![Some(7); f.body.len()]);
    let mut fast = f.clone();
    assert!(loop_minmax(&mut fast, &mut || {}));
    assert_eq!(fast.origins.as_ref().map(Vec::len), Some(fast.body.len()));
    node(
        f,
        fast,
        r"
const cases = [[4,4,8,2],[-1,4,8,2],[4,-1,8,2]];
if (JSON.stringify(b(...cases[0])) !== '[4,2]') throw Error('tie changed winner');
",
    );
}

#[test]
fn reversed_unsigned_max_without_index() {
    let mut f = winner(I::I64GtU);
    f.body.swap(1, 2);
    f.body[3] = Ins::Op(I::I64LtU);
    f.body.drain(7..9);
    assert!(loop_minmax(&mut f, &mut || {}));
    assert!(matches!(f.body[5], Ins::Op(I::I64LtU)));
    assert!(matches!(f.body[6], Ins::Op(I::Select)));
}

#[test]
fn leave_other_assignments_conditional() {
    use I::*;
    let mut outside = winner(I32LtS);
    outside.body[0] = Ins::Op(Block(Empty));
    let mut cases = vec![outside, winner(I32LeS), winner(F32Lt)];
    for (at, ops) in [
        (5, vec![LocalGet(2), LocalTee(3)]),
        (5, vec![LocalGet(0), LocalGet(2), I32DivS]),
        (7, vec![LocalGet(1), LocalSet(3)]),
        (7, vec![LocalGet(2), LocalSet(0)]),
        (7, vec![LocalGet(2), LocalSet(1)]),
    ] {
        let mut f = winner(I32LtS);
        let end = if at == 5 { 6 } else { 9 };
        f.body.splice(at..end, ops.into_iter().map(Ins::Op));
        cases.push(f);
    }
    let mut third = winner(I32LtS);
    third
        .body
        .splice(9..9, [LocalGet(0), LocalSet(2)].map(Ins::Op));
    cases.push(third);
    for mut f in cases {
        assert!(!loop_minmax(&mut f, &mut || {}));
    }
}

#[test]
fn one_visit_per_input_instruction() {
    for count in [1, 64, 4096] {
        let mut f = winner(I::I32GtU);
        f.body = f.body[..11].repeat(count);
        let n = f.body.len();
        let mut visits = 0;
        assert!(loop_minmax(&mut f, &mut || visits += 1));
        assert_eq!(visits, n);
        assert_eq!(f.body.len(), 16 * count);
    }
}

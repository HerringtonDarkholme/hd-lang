use hd_wasm::testing::module::{Func, Ins, Module, Val};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::peel::run;
use wasm_encoder::{BlockType::Empty, MemArg};

fn repeated(width: usize, effect: &[I]) -> Func {
    let mut f = Module::default().func("observe", vec![Val::I32; 3], vec![]);
    let addr = f.local(Val::I32);
    for _ in 0..width {
        for op in [
            I::Block(Empty),
            I::Loop(Empty),
            I::LocalGet(0),
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(1),
            I::LocalGet(2),
            I::I32Const(8),
            I::I32Mul,
            I::I32Add,
            I::LocalSet(addr),
        ] {
            f.op(op);
        }
        for &op in effect {
            f.op(op);
        }
        for offset in [0, 4] {
            f.op(I::LocalGet(addr));
            f.op(I::I32Load(MemArg {
                offset,
                align: 2,
                memory_index: 0,
            }));
            f.op(I::Drop);
        }
        for op in [
            I::LocalGet(0),
            I::I32Const(1),
            I::I32Sub,
            I::LocalSet(0),
            I::Br(0),
            I::End,
            I::End,
        ] {
            f.op(op);
        }
    }
    f
}

#[test]
fn only_the_first_trip_reads_an_invariant_address() {
    let trial = |width| {
        let mut f = repeated(width, &[]);
        // Enclosing loops must never multiply planning work or copies.
        for _ in 0..20 {
            f.body.insert(0, Ins::Op(I::Loop(Empty)));
            f.op(I::End);
        }
        let mut work = 0;
        let n = f.body.len();
        assert!(run(&mut f, &vec![], &mut || work += 1));
        let mut depth = 0;
        let mut loads = 0;
        assert!(f.body.len() < 3 * n);
        let mut saw_remainder = false;
        for ins in f.body {
            match ins {
                Ins::Op(I::Loop(_)) => {
                    depth += 1;
                    if depth == 22 {
                        saw_remainder = true;
                    }
                }
                Ins::Op(I::Block(_)) => depth += 1,
                Ins::Op(I::End) => {
                    if depth == 22 {
                        saw_remainder = false;
                    }
                    depth -= 1;
                }
                Ins::Op(I::I32Load(_)) => {
                    assert!(!saw_remainder);
                    loads += 1;
                }
                _ => {}
            }
        }
        assert_eq!(loads, 2 * width);
        assert!(work <= 10 * n);
        work
    };
    let small = trial(100);
    let large = trial(1000);
    assert!(small > 0 && large <= 11 * small);
}

#[test]
fn a_bypass_write_or_changing_address_prevents_reuse() {
    let word = MemArg {
        offset: 0,
        align: 2,
        memory_index: 0,
    };
    for effect in [
        &[I::LocalGet(0), I::BrIf(0)][..],
        &[I::LocalGet(0), I::LocalSet(2)],
        &[I::LocalGet(1), I::LocalGet(0), I::I32Store(word)],
    ] {
        assert!(!run(&mut repeated(1, effect), &vec![], &mut || {}));
    }
}

#[test]
fn forward_exits_do_not_bypass_the_latch_but_conditional_reads_do() {
    for exit in [true, false] {
        let mut f = repeated(1, &[]);
        let end = f.body.len() - 3;
        f.body.insert(end, Ins::Op(I::End));
        // Branching past just the loads reaches the backedge. Exiting
        // the outer block instead leaves the loop for good.
        f.body.splice(
            2..2,
            [
                I::Block(Empty),
                I::LocalGet(1),
                I::BrIf(if exit { 2 } else { 0 }),
            ]
            .map(Ins::Op),
        );
        // The original entry test needs one more label to exit.
        f.body[7] = Ins::Op(I::BrIf(2));
        assert_eq!(run(&mut f, &vec![], &mut || {}), exit);
    }
}

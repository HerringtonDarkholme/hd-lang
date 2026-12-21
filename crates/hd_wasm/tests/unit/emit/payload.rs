use hd_base::Hash128;
use hd_wasm::testing::emit::specialize;
use hd_wasm::testing::module::{Func, Ins, Module, Of, STATIC_BASE, Sym, Val};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::rt::Helper;
use wasm_encoder::{BlockType, ValType};

const RETAIN: Hash128 = Hash128(19);

fn fresh(f: &mut Func) {
    f.i32(4);
    f.helper(Helper::Str);
}

fn check_pair(f: &mut Func, local: u32, known: bool) {
    f.get(local);
    f.retain(Sym::Inst(RETAIN));
    f.get(local);
    f.helper(Helper::ReleaseRef);
    let mut work = 0;
    specialize(f, &mut || work += 1);
    assert!(work <= 6 * (f.body.len() + f.locals.len() + 1));
    let n = f.body.len();
    let counts = |ins: Ins, expected: Sym, of: Of| matches!(ins, Ins::Count(c, _) if *f.symbol(c.to) == expected && c.of == of);
    if known {
        assert!(counts(
            f.body[n - 3],
            Sym::Helper(Helper::RetainKnown),
            Of::Known
        ));
        assert!(counts(
            f.body[n - 1],
            Sym::Helper(Helper::ReleaseKnown),
            Of::Fresh
        ));
    } else {
        assert!(counts(f.body[n - 3], Sym::Inst(RETAIN), Of::Address));
        assert!(counts(
            f.body[n - 1],
            Sym::Helper(Helper::ReleaseRef),
            Of::Address
        ));
    }
}

#[test]
fn a_join_needs_a_payload_start_on_every_arm() {
    for arm in 0..5 {
        let mut f = Module::default().func("join", vec![Val::I32], vec![]);
        let result = f.local(Val::I32);
        f.get(0);
        f.op(I::If(BlockType::Result(ValType::I32)));
        fresh(&mut f);
        f.op(I::Else);
        match arm {
            0 => f.u32(STATIC_BASE),
            1 => fresh(&mut f),
            2 => f.get(0),
            3 => {
                fresh(&mut f);
                f.i32(1);
                f.op(I::I32Add);
            }
            _ => f.u32(STATIC_BASE + 8),
        }
        f.op(I::End);
        f.set(result);
        check_pair(&mut f, result, arm <= 1);
    }
}

#[test]
fn a_late_unknown_write_reaches_every_copy_in_a_cycle_in_linear_work() {
    for unknown in [false, true] {
        let mut f = Module::default().func("cycle", vec![Val::I32], vec![]);
        let first = f.local(Val::I32);
        fresh(&mut f);
        f.set(first);
        let mut prev = first;
        for _ in 0..8192 {
            let next = f.local(Val::I32);
            f.get(prev);
            f.set(next);
            prev = next;
        }
        f.get(prev);
        f.set(first);
        if unknown {
            f.get(0);
            f.set(prev);
        }
        check_pair(&mut f, first, !unknown);
    }
}

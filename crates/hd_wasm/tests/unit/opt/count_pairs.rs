mod tests {
    use hd_base::Hash128;
    use hd_wasm::testing::module::{Func, HEAP, Ins, Module, Sym, Val, mem};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::Arity;
    use hd_wasm::testing::opt::count_pairs::{run, run_with};
    use hd_wasm::testing::rt::Helper;
    use wasm_encoder::BlockType;

    const RETAIN: Hash128 = Hash128(7);
    const OTHER: Hash128 = Hash128(9);

    /// Code a neighbour case puts between its retain and its release.
    type Between = fn(&mut Func);

    /// Locals 0 and 1 are parameters, 2 a local.
    fn function() -> Func {
        let mut f = Module::default().func("pairs", vec![Val::I32, Val::I32], vec![]);
        f.locals = vec![Val::I32];
        f
    }

    fn retain(f: &mut Func, x: u32) {
        f.get(x);
        f.retain(Sym::Inst(RETAIN));
    }

    fn release(f: &mut Func, x: u32) {
        f.get(x);
        f.helper(Helper::ReleaseRef);
    }

    /// Each count call takes one operand; `OTHER` takes none.
    fn arity(f: &Func) -> Arity {
        let mut a: Arity = Vec::new();
        for ins in &f.body {
            if let Some(id) = ins.callee() {
                if a.len() <= id.idx() {
                    a.resize(id.idx() + 1, None);
                }
                let other = matches!(&*f.symbol(id), Sym::Inst(k) if *k == OTHER);
                a[id.idx()] = Some(if other { (0, 0) } else { (1, 0) });
            }
        }
        a
    }

    fn calls(f: &Func) -> usize {
        f.body
            .iter()
            .filter(|i| matches!(i, Ins::Call(..) | Ins::Count(..)))
            .count()
    }

    fn cancels(f: &mut Func) -> bool {
        let a = arity(f);
        let before = f.body.len();
        let changed = run(f, &a);
        assert_eq!(f.body.len(), before, "a pair becomes drops in place");
        changed
    }

    #[test]
    fn an_adjacent_pair_on_one_local_cancels() {
        let mut f = function();
        retain(&mut f, 0);
        release(&mut f, 0);
        assert!(cancels(&mut f));
        assert_eq!(calls(&f), 0);
        assert_eq!(
            f.body
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::Drop)))
                .count(),
            2
        );
    }

    #[test]
    fn a_pair_across_pure_code_and_a_copy_cancels() {
        for known in [false, true] {
            let mut f = function();
            f.get(0);
            f.op(I::LocalTee(2));
            if known {
                f.helper(Helper::RetainKnown);
            } else {
                f.retain(Sym::Inst(RETAIN));
            }
            f.get(1);
            f.i32(8);
            f.op(I::I32Add);
            f.op(I::Drop);
            f.get(2);
            f.helper(if known {
                Helper::ReleaseKnown
            } else {
                Helper::ReleaseRef
            });
            assert!(cancels(&mut f), "known {known}");
            assert_eq!(calls(&f), 0);
        }
    }

    /// awfy-json's `verify_result`: the retained copy comes from a
    /// `local.tee` whose operand sits under another value on the stack.
    #[test]
    fn a_copy_under_another_stack_value_is_the_same_value() {
        let mut f = function();
        f.get(0);
        f.get(1);
        f.set(1);
        f.op(I::LocalTee(2));
        f.retain(Sym::Inst(RETAIN));
        release(&mut f, 0);
        assert!(cancels(&mut f));
        assert_eq!(calls(&f), 0);
    }

    /// The neighbours: each keeps its pair.
    #[test]
    fn a_pair_split_by_an_effect_or_another_value_stays() {
        let cases: [(&str, Between); 9] = [
            ("a call", |f| f.call(Sym::Inst(OTHER))),
            ("a release of a value that may alias", |f| release(f, 1)),
            ("a retain of a value that may alias", |f| retain(f, 1)),
            ("a store", |f| {
                f.get(1);
                f.i32(0);
                f.op(I::I32Store(mem(HEAP, 0, 2)));
            }),
            ("a load, which reads a count word or traps", |f| {
                f.get(0);
                f.op(I::I32Load(mem(HEAP, 0, 2)));
                f.op(I::Drop);
            }),
            ("a division, which traps", |f| {
                f.get(1);
                f.get(1);
                f.op(I::I32DivU);
                f.op(I::Drop);
            }),
            ("a branch", |f| {
                f.op(I::Block(BlockType::Empty));
                f.get(1);
                f.op(I::BrIf(0));
                f.op(I::End);
            }),
            ("unreachable", |f| f.op(I::Unreachable)),
            ("a new value in the local", |f| {
                f.get(1);
                f.set(0);
            }),
        ];
        for (what, between) in cases {
            let mut f = function();
            retain(&mut f, 0);
            between(&mut f);
            release(&mut f, 0);
            let before = calls(&f);
            assert!(!cancels(&mut f), "{what}");
            assert_eq!(calls(&f), before, "{what}");
        }
        // The release of another local, never copied from the retained one.
        let mut f = function();
        retain(&mut f, 0);
        release(&mut f, 1);
        assert!(!cancels(&mut f));
        // A copy overwritten before the release no longer holds the value.
        let mut f = function();
        retain(&mut f, 0);
        f.get(0);
        f.set(2);
        f.get(1);
        f.set(2);
        release(&mut f, 2);
        assert!(!cancels(&mut f));
    }

    /// Cost: one visit per instruction, whatever the width and the
    /// nesting depth; each cancelled pair is found.
    #[test]
    fn generated_width_and_depth_take_one_visit_per_instruction() {
        for width in [1000, 10000] {
            let mut f = function();
            for _ in 0..20 {
                f.op(I::Block(BlockType::Empty));
            }
            for k in 0..width {
                f.get(0);
                f.op(I::LocalTee(2));
                f.retain(Sym::Inst(RETAIN));
                // Every other pair is split by a call.
                if k % 2 == 1 {
                    f.call(Sym::Inst(OTHER));
                }
                for _ in 0..4 {
                    f.get(2);
                    f.set(2);
                }
                release(&mut f, 0);
            }
            for _ in 0..20 {
                f.op(I::End);
            }
            let a = arity(&f);
            let input = f.body.len();
            let mut visits = 0;
            assert!(run_with(&mut f, &a, &mut || visits += 1));
            assert_eq!(visits, input, "{width}");
            assert_eq!(calls(&f), 3 * width / 2, "{width}");
        }
    }
}

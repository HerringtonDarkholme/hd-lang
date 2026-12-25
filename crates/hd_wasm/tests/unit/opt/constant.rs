mod tests {
    use hd_wasm::testing::module::Ins;
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::constant::*;

    use hd_wasm::testing::module::Func;

    use hd_wasm::testing::module::Val;
    use wasm_encoder::{BlockType, MemArg};

    fn function(body: Vec<I>) -> Func {
        let mut f = Func::default();
        f.params = vec![Val::I32];
        f.locals = vec![Val::I32, Val::I64];
        f.body = body.into_iter().map(Ins::Op).collect();
        f.origins = Some((0..f.body.len()).map(|i| u32::try_from(i).ok()).collect());
        f
    }

    /// A float times 2.0 of a local's value, a tee's among them, is an add
    /// when the pipeline asks; any other operand or constant, or a
    /// pipeline that does not ask, keeps the multiply.
    #[test]
    fn doubling_a_local_is_an_add_on_request() {
        let two = I::F64Const(2.0_f64.into());
        let mut f = function(vec![two, I::LocalGet(1), I::F64Mul]);
        f.params = vec![Val::I32, Val::F64];
        assert!(run(&mut f, &|_, _| None, true));
        let add = [I::LocalGet(1), I::LocalGet(1), I::F64Add];
        assert_eq!(format!("{:?}", f.body), format!("{:?}", add.map(Ins::Op)));
        let tee = vec![
            I::I32Const(8),
            I::F32Load(MemArg {
                offset: 0,
                align: 2,
                memory_index: 0,
            }),
            I::LocalTee(1),
            I::F32Const(2.0_f32.into()),
            I::F32Mul,
        ];
        let mut f = function(tee.clone());
        f.params = vec![Val::I32, Val::F32];
        assert!(run(&mut f, &|_, _| None, true));
        let read = [I::LocalTee(1), I::LocalGet(1), I::F32Add];
        assert_eq!(
            format!("{:?}", &f.body[2..]),
            format!("{:?}", read.map(Ins::Op))
        );
        let load = vec![tee[0], tee[1], tee[3], tee[4]];
        for (body, double) in [
            (
                vec![I::LocalGet(1), I::F64Const(2.5_f64.into()), I::F64Mul],
                true,
            ),
            (load, true),
            (vec![I::LocalGet(1), two, I::F64Mul], false),
        ] {
            let mut f = function(body.clone());
            f.params = vec![Val::I32, Val::F64];
            run(&mut f, &|_, _| None, double);
            assert_eq!(
                format!("{:?}", f.body),
                format!("{:?}", body.into_iter().map(Ins::Op).collect::<Vec<_>>())
            );
        }
    }

    #[test]
    fn rotations_fold_bits_and_mask_the_count() {
        for (value, count, op, expected) in [
            (
                I::I32Const(i32::MIN + 1),
                I::I32Const(-1),
                I::I32Rotl,
                I::I32Const(-1_073_741_824),
            ),
            (
                I::I32Const(i32::MIN + 1),
                I::I32Const(33),
                I::I32Rotr,
                I::I32Const(-1_073_741_824),
            ),
            (
                I::I64Const(i64::MIN + 1),
                I::I64Const(-1),
                I::I64Rotl,
                I::I64Const(-4_611_686_018_427_387_904),
            ),
            (
                I::I64Const(i64::MIN + 1),
                I::I64Const(65),
                I::I64Rotr,
                I::I64Const(-4_611_686_018_427_387_904),
            ),
        ] {
            let mut f = function(vec![value, count, op]);
            assert!(run(&mut f, &|_, _| None, true));
            assert_eq!(
                format!("{:?}", f.body),
                format!("{:?}", [Ins::Op(expected)])
            );
        }
        for (count, op) in [
            (I::I32Const(32), I::I32Rotl),
            (I::I32Const(-32), I::I32Rotr),
        ] {
            let mut f = function(vec![I::LocalGet(0), count, op]);
            assert!(run(&mut f, &|_, _| None, true));
            assert_eq!(
                format!("{:?}", f.body),
                format!("{:?}", [Ins::Op(I::LocalGet(0))])
            );
        }
    }

    /// An optimized body names static data by symbol and offset, so data
    /// that grows before it changes none of its instructions: address
    /// arithmetic through a local folds the offset and keeps the symbol,
    /// and a nonzero address tests true (#2826).
    #[test]
    fn address_arithmetic_folds_the_offset_and_keeps_the_symbol() {
        use hd_wasm::testing::module::{DataAddr, DataId, HEAP, Module, mem};
        let body = |len: usize| {
            let mut m = Module::default();
            m.static_bytes(&vec![b'a'; len], 1);
            let text = m.static_bytes(b"the text after it", 1);
            let mut f = function(Vec::new());
            f.static_addr(text);
            f.body.extend([
                Ins::Op(I::LocalSet(1)),
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::I32Const(4)),
                Ins::Op(I::I32Add),
                Ins::Op(I::I32Load8U(mem(HEAP, 0, 0))),
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::I32Eqz),
            ]);
            f.origins = None;
            run(&mut f, &|_, _| None, true);
            format!("{:?}", f.body)
        };
        let [short, long] = [body(3), body(40)];
        assert_eq!(
            short, long,
            "an edit of earlier data changes no instruction"
        );
        let text = DataAddr {
            data: DataId(1 << 31 | 1),
            offset: 4,
        };
        let expected = [
            Ins::Static(DataAddr { offset: 0, ..text }),
            Ins::Op(I::LocalSet(1)),
            Ins::Static(text),
            Ins::Op(I::I32Load8U(mem(HEAP, 0, 0))),
            Ins::Op(I::I32Const(0)),
        ];
        assert_eq!(short, format!("{expected:?}"));
    }

    #[test]
    fn a_load_of_static_data_at_a_constant_address_is_its_word() {
        use hd_wasm::testing::module::{SymId, mem};
        let code = SymId(7);
        // A closure object's address, through a local, then its code at
        // offset 0 and an unknown word at offset 4.
        let mut f = function(Vec::new());
        f.body = vec![
            Ins::VTable(3),
            Ins::Op(I::LocalSet(1)),
            Ins::Op(I::LocalGet(1)),
            Ins::Op(I::I32Load(mem(0, 0, 2))),
            Ins::Op(I::LocalGet(1)),
            Ins::Op(I::I32Load(mem(0, 4, 2))),
        ];
        f.origins = Some((0..f.body.len()).map(|i| u32::try_from(i).ok()).collect());
        let words = |k: usize, offset: u64| (k == 3 && offset == 0).then_some(Ins::TableSlot(code));
        assert!(run(&mut f, &words, true));
        assert_eq!(
            f.body
                .iter()
                .filter(|i| matches!(i, Ins::TableSlot(s) if *s == code))
                .count(),
            1
        );
        assert_eq!(
            f.body
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::I32Load(_))))
                .count(),
            1
        );
    }

    #[test]
    fn constants_cross_selected_arms_but_effects_and_labels_stay() {
        let mut f = function(vec![
            I::I32Const(32),
            I::LocalTee(0),
            I::LocalSet(1),
            I::LocalGet(0),
            I::I32Const(128),
            I::I32LtU,
            I::If(BlockType::Empty),
            I::LocalGet(1),
            I::I32Const(64),
            I::I32GtU,
            I::If(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::I64Const(7),
            I::LocalSet(2),
            I::Else,
            I::Unreachable,
            I::End,
            I::LocalGet(2),
            I::I32Const(0),
            I::I64ExtendI32U,
            I::I64Shl,
        ]);
        assert!(run(&mut f, &|_, _| None, true));
        assert!(!f.body.iter().any(|i| matches!(
            i,
            Ins::Op(I::If(_) | I::Else | I::Unreachable | I::I64Shl | I::I32LtU | I::I32GtU)
        )));
        // The arms that run take their `if`s' places, so the write stays
        // and the read after them is its literal, kept as a tee.
        assert!(
            !f.body
                .iter()
                .any(|i| matches!(i, Ins::Op(I::Block(_) | I::End)))
        );
        assert!(matches!(
            f.body[f.body.len() - 2..],
            [Ins::Op(I::I64Const(7)), Ins::Op(I::LocalTee(2))]
        ));
        assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
    }

    #[test]
    fn unknown_joins_loop_backedges_and_label_exits_discard_facts() {
        for control in [
            I::If(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::Block(BlockType::Empty),
        ] {
            let mut f = function(vec![
                I::I32Const(7),
                I::LocalSet(1),
                I::LocalGet(0),
                control,
                I::I32Const(8),
                I::LocalSet(1),
                I::Br(0),
                I::I32Const(9),
                I::LocalSet(1),
                I::End,
                I::LocalGet(1),
            ]);
            run(&mut f, &|_, _| None, true);
            assert!(matches!(f.body.last(), Some(Ins::Op(I::LocalGet(1)))));
        }
        // A no-else conditional joins its skipped path too.
        let mut f = function(vec![
            I::LocalGet(0),
            I::If(BlockType::Empty),
            I::I32Const(3),
            I::LocalSet(1),
            I::End,
            I::LocalGet(1),
        ]);
        run(&mut f, &|_, _| None, true);
        assert!(matches!(f.body.last(), Some(Ins::Op(I::LocalGet(1)))));
    }

    /// A declared local starts zero: a flag no path sets folds the branch
    /// it guards, while a parameter and a local a loop writes stay reads.
    #[test]
    fn a_declared_local_reads_its_zero_until_a_write_may_reach() {
        let mut f = function(vec![
            I::LocalGet(1),
            I::If(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::LocalGet(0),
            I::Drop,
        ]);
        assert!(run(&mut f, &|_, _| None, true));
        assert!(
            !f.body
                .iter()
                .any(|i| matches!(i, Ins::Op(I::If(_) | I::Unreachable)))
        );
        assert!(f.body.iter().any(|i| matches!(i, Ins::Op(I::LocalGet(0)))));
        let mut f = function(vec![
            I::Loop(BlockType::Empty),
            I::LocalGet(1),
            I::Drop,
            I::I32Const(1),
            I::LocalSet(1),
            I::LocalGet(0),
            I::BrIf(0),
            I::End,
        ]);
        run(&mut f, &|_, _| None, true);
        assert!(matches!(f.body[1], Ins::Op(I::LocalGet(1))));
    }

    /// An arm that runs takes its `if`'s place, each branch past it
    /// naming one label fewer, unless a branch names the `if` itself,
    /// which keeps a `block` of the same depth.
    #[test]
    fn a_selected_arm_drops_its_label_unless_a_branch_names_it() {
        for (target, kept) in [(1, false), (0, true)] {
            let mut f = function(vec![
                I::Block(BlockType::Empty),
                I::I32Const(1),
                I::If(BlockType::Empty),
                I::LocalGet(0),
                I::BrIf(target),
                I::End,
                I::End,
            ]);
            assert!(run(&mut f, &|_, _| None, true));
            let body: Vec<String> = f.body.iter().map(|i| format!("{i:?}")).collect();
            let want = if kept {
                ["Block", "Block", "LocalGet(0)", "BrIf(0)", "End", "End"].as_slice()
            } else {
                ["Block", "LocalGet(0)", "BrIf(0)", "End"].as_slice()
            };
            assert_eq!(body.len(), want.len(), "{body:?}");
            assert!(
                body.iter().zip(want).all(|(b, w)| b.contains(w)),
                "{body:?}"
            );
        }
    }

    #[test]
    fn signed_unsigned_and_masked_shifts_match_wasm_integer_rules() {
        for (op, expected) in [
            (I::I32LtU, 0),
            (I::I32LtS, 1),
            (I::I32GtU, 1),
            (I::I32GeS, 0),
        ] {
            assert!(
                matches!(evaluate(op, &[Ins::Op(I::I32Const(-1)), Ins::Op(I::I32Const(2))]), Some((2, I::I32Const(value))) if value == expected)
            );
        }
        assert!(matches!(
            evaluate(
                I::I64ShrU,
                &[Ins::Op(I::I64Const(-1)), Ins::Op(I::I64Const(65))]
            ),
            Some((2, I::I64Const(i64::MAX)))
        ));
        let mut f = function(vec![I::LocalGet(0), I::I32Const(32), I::I32Shl]);
        assert!(run(&mut f, &|_, _| None, true));
        assert!(matches!(f.body.as_slice(), [Ins::Op(I::LocalGet(0))]));
        // Keep trapping division for runtime; Wasm MIN % -1 is zero.
        assert!(
            evaluate(
                I::I32DivS,
                &[Ins::Op(I::I32Const(1)), Ins::Op(I::I32Const(0))]
            )
            .is_none()
        );
    }

    #[test]
    fn safe_division_and_remainders_fold_without_hiding_traps() {
        for (op, expected) in [(I::I32DivS, -3), (I::I32RemS, -2)] {
            assert!(
                matches!(evaluate(op, &[Ins::Op(I::I32Const(-17)), Ins::Op(I::I32Const(5))]), Some((2, I::I32Const(value))) if value == expected)
            );
        }
        assert!(matches!(
            evaluate(
                I::I64DivU,
                &[Ins::Op(I::I64Const(-1)), Ins::Op(I::I64Const(7))]
            ),
            Some((2, I::I64Const(2_635_249_153_387_078_802)))
        ));
        assert!(matches!(
            evaluate(
                I::I64RemS,
                &[Ins::Op(I::I64Const(i64::MIN)), Ins::Op(I::I64Const(-1))]
            ),
            Some((2, I::I64Const(0)))
        ));
        assert!(
            evaluate(
                I::I64DivS,
                &[Ins::Op(I::I64Const(i64::MIN)), Ins::Op(I::I64Const(-1))]
            )
            .is_none()
        );
        for op in [I::I64DivS, I::I64DivU, I::I64RemS, I::I64RemU] {
            assert!(evaluate(op, &[Ins::Op(I::I64Const(7)), Ins::Op(I::I64Const(0))]).is_none());
        }
    }

    #[test]
    fn unconsumed_tees_stay_compact_in_one_walk() {
        for width in [1, 1_000, 10_000] {
            let mut body = vec![I::I32Const(24)];
            body.extend(std::iter::repeat_n(I::LocalTee(1), width));
            body.push(I::Drop);
            let mut f = function(body);
            let n = f.body.len();
            let mut visits = 0;
            assert!(!run_with(&mut f, &|_, _| None, true, &mut || visits += 1));
            assert_eq!(f.body.len(), n);
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Op(I::LocalTee(1))))
                    .count(),
                width
            );
            assert!(visits <= 5 * n);
            assert_eq!(f.origins.as_ref().map(Vec::len), Some(n));
        }
    }

    #[test]
    fn surviving_local_reads_avoid_rematerializing_constants() {
        let mut f = function(vec![
            I::I32Const(24),
            I::LocalSet(1),
            I::LocalGet(0),
            I::LocalGet(1),
            I::LocalSet(0),
            I::Drop,
        ]);
        run(&mut f, &|_, _| None, true);
        assert!(matches!(f.body[3], Ins::Op(I::LocalGet(1))));
        let mut f = function(vec![
            I::I32Const(3),
            I::LocalSet(1),
            I::LocalGet(1),
            I::I32Eqz,
        ]);
        run(&mut f, &|_, _| None, true);
        assert!(matches!(f.body.last(), Some(Ins::Op(I::I32Const(0)))));
    }

    #[test]
    fn different_literal_bits_keep_the_store() {
        use wasm_encoder::{Ieee32, Ieee64};
        for (a, b) in [
            (I::I32Const(24), I::I32Const(25)),
            (I::I64Const(24), I::I64Const(25)),
            (
                I::F32Const(Ieee32::new(0)),
                I::F32Const(Ieee32::new(1 << 31)),
            ),
            (
                I::F64Const(Ieee64::new(0x7ff8_0000_0000_0001)),
                I::F64Const(Ieee64::new(0x7ff8_0000_0000_0002)),
            ),
        ] {
            let mut f = function(vec![a, I::LocalSet(1), b, I::Drop]);
            compact_tees(&mut f, &[], &mut || {});
            assert!(matches!(f.body[1], Ins::Op(I::LocalSet(1))));
            assert_eq!(f.body.len(), 4);
        }
    }

    #[test]
    fn generated_width_and_depth_count_linear_work() {
        for (width, depth) in [(1_000, 20), (10_000, 20), (1_000, 1_000)] {
            let mut body = vec![I::Block(BlockType::Empty); depth];
            for _ in 0..width {
                body.extend([I::I32Const(3), I::LocalSet(1), I::LocalGet(1), I::Drop]);
            }
            body.extend(std::iter::repeat_n(I::End, depth));
            let mut f = function(body);
            let n = f.body.len();
            let mut visits = 0;
            run_with(&mut f, &|_, _| None, true, &mut || visits += 1);
            assert_eq!(visits, 3 * n);
            assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
        }
    }
}

mod tests {
    use hd_wasm::testing::module::{Func, Ins, Val, mem};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::loop_bases;
    use wasm_encoder::BlockType::Empty;

    /// A loop over `i` (local 1) below `n` (param 0) that adds the byte at
    /// `b + i + 16` (local 2) into local 3, with `extra` before its `br`.
    fn scan(extra: &[I]) -> Vec<Ins> {
        let mut body = vec![
            I::Block(Empty),
            I::Loop(Empty),
            I::LocalGet(1),
            I::LocalGet(0),
            I::I32GeU,
            I::BrIf(1),
            I::LocalGet(3),
            I::LocalGet(2),
            I::LocalGet(1),
            I::I32Add,
            I::I32Load8U(mem(0, 16, 0)),
            I::I32Add,
            I::LocalSet(3),
            I::LocalGet(2),
            I::LocalGet(1),
            I::I32Add,
            I::I32Const(0),
            I::I32Store8(mem(0, 17, 0)),
            I::LocalGet(1),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(1),
        ];
        body.extend_from_slice(extra);
        body.extend([I::Br(0), I::End, I::End]);
        body.into_iter().map(Ins::Op).collect()
    }

    fn function(body: Vec<Ins>) -> Func {
        let mut f =
            hd_wasm::testing::module::Module::default().func("scan", vec![Val::I32], vec![]);
        f.locals = vec![Val::I32; 3];
        f.body = body;
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    /// Each instruction of `f`, written out: `Op` has no `PartialEq`.
    fn ops(f: &Func) -> Vec<String> {
        f.body.iter().map(|i| format!("{i:?}")).collect()
    }

    fn op(i: I) -> String {
        format!("{:?}", Ins::Op(i))
    }

    /// The base and the least offset go into a new local before the loop;
    /// the load's offset drops to 0 and the store's to 1.
    #[test]
    fn an_invariant_base_takes_the_least_offset_before_the_loop() {
        let mut f = function(scan(&[]));
        assert!(loop_bases(&mut f, &vec![]));
        let body = ops(&f);
        assert_eq!(
            body[1..5],
            [
                op(I::LocalGet(2)),
                op(I::I32Const(16)),
                op(I::I32Add),
                op(I::LocalSet(4))
            ]
        );
        assert!(body[5].contains("Loop"));
        assert!(!body[6..].contains(&op(I::LocalGet(2))));
        assert!(body.contains(&op(I::I32Load8U(mem(0, 0, 0)))));
        assert!(body.contains(&op(I::I32Store8(mem(0, 1, 0)))));
        assert_eq!(f.locals.len(), 4);
        assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
    }

    /// A base the loop writes, or reads outside an address, stays.
    #[test]
    fn a_written_or_otherwise_read_base_stays() {
        for extra in [
            &[I::LocalGet(1), I::LocalSet(2)][..],
            &[I::LocalGet(2), I::I32Load(mem(0, 4, 2)), I::Drop][..],
        ] {
            let mut f = function(scan(extra));
            let before = ops(&f);
            assert!(!loop_bases(&mut f, &vec![]));
            assert_eq!(ops(&f), before);
        }
    }

    /// An outer loop's base stays: only an innermost loop's moves.
    #[test]
    fn an_outer_loops_base_stays() {
        let mut body = scan(&[]);
        let inner = body.clone();
        body.splice(2..2, [Ins::Op(I::Loop(Empty)), Ins::Op(I::End)]);
        let mut f = function(body);
        assert!(!loop_bases(&mut f, &vec![]));
        let mut f = function(inner);
        assert!(loop_bases(&mut f, &vec![]));
    }

    // Two adjacent expressions, with a step and scale whose product
    // wraps. The input base itself can wrap on either addition.
    fn adjacent(reuse: bool, extra: &[I]) -> Func {
        use I::*;
        let mut f = hd_wasm::testing::module::Module::default().func(
            "scan",
            vec![Val::I32],
            vec![Val::I32],
        );
        f.locals = vec![Val::I32; 2];
        let mut body = vec![
            I32Const(8),
            LocalSet(1),
            Block(Empty),
            Loop(Empty),
            LocalGet(1),
            I32Eqz,
            BrIf(1),
            LocalGet(2),
            LocalGet(0),
            LocalGet(1),
            I32Const(i32::MAX),
            I32Mul,
            I32Add,
            I32Xor,
            LocalGet(0),
            LocalGet(1),
            I32Const(2),
            I32Sub,
            I32Const(i32::MAX),
            I32Mul,
            I32Add,
            I32Add,
        ];
        if reuse {
            body.extend([
                LocalGet(0),
                LocalGet(1),
                I32Const(i32::MAX),
                I32Mul,
                I32Add,
                I32Xor,
            ]);
        }
        body.push(LocalSet(2));
        body.extend_from_slice(extra);
        body.extend([
            LocalGet(1),
            I32Const(2),
            I32Sub,
            LocalSet(1),
            Br(0),
            End,
            End,
            LocalGet(2),
        ]);
        f.body = body.into_iter().map(Ins::Op).collect();
        f.origins = Some(vec![Some(10); f.body.len()]);
        f
    }

    #[test]
    fn current_and_next_share_one_wrapping_stride() {
        let f = adjacent(true, &[]);
        let mut fast = f.clone();
        assert!(loop_bases(&mut fast, &vec![]));
        assert_eq!(fast.origins.as_ref().map(Vec::len), Some(fast.body.len()));
        assert_eq!(
            fast.body
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::I32Mul)))
                .count(),
            1
        );
        crate::opt::bounds::tests::node(
            f,
            fast,
            "const cases=[[0],[1],[-1],[2147483647],[-2147483648]];",
        );
    }

    #[test]
    fn two_uses_do_not_cover_setup_and_latch() {
        let mut f = adjacent(false, &[]);
        assert!(!loop_bases(&mut f, &vec![]));
    }

    #[test]
    fn a_second_writer_or_live_base_prevents_strength_reduction() {
        use I::*;
        for extra in [
            [I32Const(0), LocalSet(0)],
            [I32Const(0), LocalSet(1)],
            [LocalGet(0), Drop],
        ] {
            let mut f = adjacent(true, &extra);
            assert!(!loop_bases(&mut f, &vec![]));
        }
    }
}

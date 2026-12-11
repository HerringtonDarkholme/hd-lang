mod tests {
    use hd_base::SliceSort as _;
    use hd_wasm::testing::module::{Func, HEAP, Ins, Site, SymId, Val};
    use hd_wasm::testing::op::{Op as I, simd};
    use hd_wasm::testing::opt::byte_search::*;
    use wasm_encoder::BlockType::Empty;
    use wasm_encoder::MemArg;

    const BYTE: MemArg = MemArg {
        offset: 0,
        align: 0,
        memory_index: HEAP,
    };

    /// `while i < len && base[i] != C: i += 1` over params `base` (0) and
    /// `len` (1), with the index in local 2; `tests` are the byte tests,
    /// each the instructions that leave the comparison on the stack.
    fn search(tests: &[Vec<I>], step: i32) -> Vec<I> {
        let mut body = vec![
            I::Block(Empty),
            I::Loop(Empty),
            I::LocalGet(2),
            I::LocalGet(1),
            I::I32LtU,
            I::I32Eqz,
            I::BrIf(1),
        ];
        for test in tests {
            body.extend([
                I::LocalGet(0),
                I::LocalGet(2),
                I::I32Add,
                I::I32Load8U(BYTE),
            ]);
            body.extend(test.iter().copied());
            body.push(I::BrIf(1));
        }
        body.extend([
            I::LocalGet(2),
            I::I32Const(step),
            I::I32Add,
            I::LocalSet(2),
            I::Br(0),
            I::End,
            I::End,
        ]);
        body
    }

    fn equals(byte: i32) -> Vec<I> {
        vec![I::I32Const(byte), I::I32Eq]
    }

    fn function(body: Vec<I>, locals: usize) -> Func {
        let mut f = hd_wasm::testing::module::Module::default().func(
            "search",
            vec![Val::I32, Val::I32],
            vec![Val::I32],
        );
        f.locals = vec![Val::I32; locals];
        f.body = body.into_iter().map(Ins::Op).collect();
        f.body.push(Ins::Op(I::LocalGet(2)));
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    /// The plain instructions of `f`.
    fn ops(f: &Func) -> Vec<I> {
        (f.body.iter())
            .filter_map(|i| match i {
                Ins::Op(op) => Some(*op),
                _ => None,
            })
            .collect()
    }

    fn splat(b: u8) -> (u64, u64) {
        let lanes = u64::from_le_bytes([b; 8]);
        (lanes, lanes)
    }

    /// What `f`'s 16-byte compares test against, by kind: splatted bytes,
    /// and whether it swizzles a bit table.
    fn lanes(f: &Func) -> (Vec<(u64, u64)>, bool) {
        let ops = ops(f);
        let consts = (ops.iter())
            .filter_map(|i| match i {
                I::V128Const(lo, hi) => Some((*lo, *hi)),
                _ => None,
            })
            .collect();
        let table = (ops.iter()).any(|i| matches!(i, I::Simd(code, _) if *code == simd::SWIZZLE));
        (consts, table)
    }

    #[test]
    fn a_search_for_one_byte_tests_16_bytes_at_a_time_before_its_backedge() {
        let mut f = function(search(&[equals(10)], 1), 1);
        let (rewritten, loops) = hd_wasm::work::count_byte_searches(|| run(&mut f));
        assert!(rewritten);
        assert_eq!(loops, 1);
        assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
        // In place: one 16-byte load, compared with the splatted byte; a
        // function that called nothing still calls nothing.
        let ops = ops(&f);
        let loads =
            (ops.iter()).filter(|i| matches!(i, I::SimdMem(code, _) if *code == simd::LOAD));
        assert_eq!(loads.count(), 1);
        assert_eq!(lanes(&f), (vec![splat(10)], false));
        assert!(f.body.iter().all(|i| !matches!(i, Ins::Call(..))));
        // The vector loop sits in a block of its own just before `br 0`.
        let backedge = (f.body.iter()).rposition(|i| matches!(i, Ins::Op(I::Br(0))));
        let load = (f.body.iter()).position(|i| matches!(i, Ins::Op(I::SimdMem(..))));
        assert!(load < backedge);
    }

    #[test]
    fn constant_sets_and_invariant_needles_pick_their_lanes() {
        // A few members: one compare each.
        let mut f = function(search(&[equals(10), equals(13)], 1), 1);
        assert!(run(&mut f));
        let (mut consts, table) = lanes(&f);
        consts.sort_stable();
        assert_eq!((consts, table), (vec![splat(10), splat(13)], false));
        // `b < 48 || b > 57`: everything but the digits, two span compares.
        let ranges = [
            vec![I::I32Const(48), I::I32LtU],
            vec![I::I32Const(57), I::I32GtU],
        ];
        let mut f = function(search(&ranges, 1), 1);
        assert!(run(&mut f));
        let (consts, table) = lanes(&f);
        assert!(!table && consts.len() <= 4, "{consts:?}");
        // Five scattered members: the bit table.
        let odd: Vec<Vec<I>> = [1, 3, 5, 7, 9].into_iter().map(equals).collect();
        let mut f = function(search(&odd, 1), 1);
        assert!(run(&mut f));
        let (consts, table) = lanes(&f);
        assert!(table);
        assert!(consts.contains(&(0x2AA, 0)), "{consts:?}");
        // A needle in a local the loop never writes, guarded below 256.
        let mut f = function(search(&[vec![I::LocalGet(3), I::I32Eq]], 1), 2);
        assert!(run(&mut f));
        let ops = ops(&f);
        assert!(ops.iter().any(|i| matches!(i, I::I32Const(255))));
        assert!(
            ops.iter()
                .any(|i| matches!(i, I::Simd(code, _) if *code == simd::SPLAT))
        );
    }

    /// The instructions a match runs after it sets the index, to the end
    /// of the vector loop's `if`.
    fn after_match(f: &Func) -> Vec<I> {
        let ops = ops(f);
        let ctz = ops.iter().position(|i| matches!(i, I::I32Ctz)).unwrap_or(0);
        ops[ctz + 3..]
            .iter()
            .copied()
            .take_while(|i| !matches!(i, I::End))
            .collect()
    }

    #[test]
    fn a_match_leaves_by_the_label_every_byte_test_shares() {
        // The byte test leaves to the outer block, as the loop's test does.
        let mut f = function(search(&[equals(10)], 1), 1);
        assert!(run(&mut f));
        assert!(matches!(after_match(&f)[..], [I::Br(5)]));
        // A bounds check that panics is the loop's own: a match is below
        // every limit, and fewer than 16 bytes before one run in the loop.
        let mut body = search(&[equals(10)], 1);
        let check = [
            I::LocalGet(2),
            I::LocalGet(3),
            I::I32GeU,
            I::If(Empty),
            I::Unreachable,
            I::End,
        ];
        body.splice(7..7, check);
        let mut f = function(body, 2);
        assert!(run(&mut f));
        assert!(matches!(after_match(&f)[..], [I::Br(5)]));
        // A second induction variable steps before the match leaves.
        let mut body = search(&[equals(10)], 1);
        body.splice(
            14..14,
            [I::LocalGet(3), I::I32Const(2), I::I32Add, I::LocalSet(3)],
        );
        let mut f = function(body, 2);
        assert!(run(&mut f));
        let after = after_match(&f);
        assert!(matches!(after.last(), Some(I::Br(5))), "{after:?}");
        assert!(after.iter().any(|i| matches!(i, I::LocalSet(3))));
        // A byte test that returns runs the loop on to its `return`.
        let mut body = search(&[], 1);
        let returns = [
            I::LocalGet(0),
            I::LocalGet(2),
            I::I32Add,
            I::I32Load8U(BYTE),
            I::I32Const(10),
            I::I32Eq,
            I::If(Empty),
            I::LocalGet(2),
            I::Return,
            I::End,
        ];
        body.splice(7..7, returns);
        let mut f = function(body, 1);
        assert!(run(&mut f));
        assert!(matches!(after_match(&f)[..], [I::Br(2)]));
    }

    #[test]
    fn a_loop_that_does_more_than_search_keeps_its_loop() {
        let insert = |at: usize, extra: Vec<Ins>| {
            let mut body: Vec<Ins> = (search(&[equals(10)], 1).into_iter())
                .map(Ins::Op)
                .collect();
            body.splice(at..at, extra);
            body
        };
        let store = vec![
            Ins::Op(I::LocalGet(0)),
            Ins::Op(I::I32Const(0)),
            Ins::Op(I::I32Store8(BYTE)),
        ];
        let call = vec![Ins::Call(SymId(0), Site::default())];
        // The needle steps with the index.
        let moving = {
            let mut body = search(&[vec![I::LocalGet(3), I::I32Eq]], 1);
            body.splice(
                14..14,
                [I::LocalGet(3), I::I32Const(1), I::I32Add, I::LocalSet(3)],
            );
            body.into_iter().map(Ins::Op).collect()
        };
        // The byte test comes before the limit.
        let late_limit = {
            let body = search(&[equals(10)], 1);
            let mut out = body[..2].to_vec();
            out.extend_from_slice(&body[7..14]);
            out.extend_from_slice(&body[2..7]);
            out.extend_from_slice(&body[14..]);
            out.into_iter().map(Ins::Op).collect()
        };
        let signed = {
            let mut body = search(&[equals(10)], 1);
            body[4] = I::I32LtS;
            body.into_iter().map(Ins::Op).collect()
        };
        let continues = {
            let mut body = search(&[equals(10)], 1);
            body[13] = I::BrIf(0);
            body.into_iter().map(Ins::Op).collect()
        };
        for body in [
            (search(&[equals(10)], 2).into_iter())
                .map(Ins::Op)
                .collect(),
            insert(14, store),
            insert(14, call),
            moving,
            late_limit,
            signed,
            continues,
        ] {
            let mut f = function(Vec::new(), 2);
            let tail = f.body.pop();
            f.body = body;
            f.body.extend(tail);
            f.origins = Some(vec![None; f.body.len()]);
            assert!(!run(&mut f), "{:?}", f.body);
        }
    }

    #[test]
    fn a_temporary_read_after_the_loop_keeps_it() {
        // The byte goes through local 3 before its test.
        let body = |after: bool| {
            let mut body = search(&[vec![I::LocalTee(3), I::I32Const(10), I::I32Eq]], 1);
            if after {
                body.extend([I::LocalGet(3), I::Drop]);
            }
            body
        };
        let mut f = function(body(false), 2);
        assert!(run(&mut f));
        let mut f = function(body(true), 2);
        assert!(!run(&mut f));
    }

    /// The pass reads each instruction a bounded number of times: at
    /// width 1000 (loops, or byte tests in one loop) and at depth 20.
    #[test]
    fn work_is_linear_in_the_body_at_width_1000_and_depth_20() {
        let measure = |loops: usize, tests: usize| {
            let mut body = vec![I::Block(Empty); 20];
            let tests: Vec<Vec<I>> = (0..tests)
                .map(|k| equals(i32::try_from(k % 256).unwrap_or(0)))
                .collect();
            for _ in 0..loops {
                body.extend(search(&tests, 1));
            }
            body.extend(vec![I::End; 20]);
            let mut f = function(body, 1);
            let n = f.body.len();
            let mut visits = 0;
            let (rewritten, rewrites) =
                hd_wasm::work::count_byte_searches(|| rewrite(&mut f, &mut || visits += 1));
            assert!(rewritten);
            assert_eq!(rewrites, loops as u64);
            assert!(visits <= 6 * n, "{visits} visits for {n} instructions");
            (n, visits)
        };
        for (loops, tests) in [(1, 1), (1000, 1), (1, 1000), (1000, 3)] {
            measure(loops, tests);
        }
        let (small, few) = measure(1, 100);
        let (large, many) = measure(1, 1000);
        // Ten times the tests is ten times the work, within the fixed part.
        assert!(many * small <= few * large * 11 / 10, "{few} -> {many}");
    }
}

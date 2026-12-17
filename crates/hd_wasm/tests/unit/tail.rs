mod tests {
    use hd_wasm::testing::module::{Global, Ins, Module, Site, Sym, SymId, Val};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::tail::lower;
    use wasm_encoder::BlockType;

    const MARKED: Site = Site {
        tail: true,
        ..Site::at(None)
    };

    /// Lowers `body`, in a function of one `i64` result whose marked
    /// calls return `callee`, and gives the body back.
    fn lowered(body: Vec<Ins>, callee: &[Val]) -> Vec<Ins> {
        let m = Module::default();
        let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
        f.body = body;
        // Another function: the calls are not of `f` itself.
        lower(&mut f, SymId(1), &|_| Some(callee.to_vec()));
        f.body
    }

    fn call() -> Ins {
        Ins::Call(hd_wasm::testing::module::SymId(0), MARKED)
    }

    fn jumps(body: &[Ins]) -> usize {
        body.iter()
            .filter(|i| matches!(i, Ins::Call(_, s) | Ins::CallIndirect(_, s) if s.tail))
            .count()
    }

    #[test]
    fn a_marked_call_jumps_only_where_its_function_returns_its_result() {
        let get = Ins::Op(I::LocalGet(0));
        // The body's end, a `return`, and an `else` arm's way to the end.
        assert_eq!(jumps(&lowered(vec![get, call()], &[Val::I64])), 1);
        let out = lowered(vec![get, call(), Ins::Op(I::Return)], &[Val::I64]);
        assert_eq!(
            (jumps(&out), out.len()),
            (1, 2),
            "the `return` after it goes"
        );
        let arms = vec![
            get,
            Ins::Op(I::I32WrapI64),
            Ins::Op(I::If(BlockType::Result(wasm_encoder::ValType::I64))),
            get,
            call(),
            Ins::Op(I::Else),
            get,
            call(),
            Ins::Op(I::End),
        ];
        assert_eq!(jumps(&lowered(arms, &[Val::I64])), 2);
        // A `br` out of a block to the end; the result kept in a local.
        let out = vec![
            Ins::Op(I::Block(BlockType::Result(wasm_encoder::ValType::I64))),
            get,
            call(),
            Ins::Op(I::Br(0)),
            Ins::Op(I::End),
            Ins::Op(I::LocalSet(0)),
            Ins::Op(I::LocalGet(0)),
        ];
        assert_eq!(jumps(&lowered(out, &[Val::I64])), 1);
    }

    #[test]
    fn a_marked_call_stays_a_call_where_code_follows_or_types_differ() {
        let get = Ins::Op(I::LocalGet(0));
        // Code after it, a `br` back to a loop, or a result kept in a local
        // another value replaces.
        let after = vec![get, call(), Ins::Op(I::I64Const(1)), Ins::Op(I::I64Add)];
        assert_eq!(jumps(&lowered(after, &[Val::I64])), 0);
        let looping = vec![
            Ins::Op(I::Loop(BlockType::Empty)),
            get,
            call(),
            Ins::Op(I::Drop),
            Ins::Op(I::Br(0)),
            Ins::Op(I::End),
            get,
        ];
        assert_eq!(jumps(&lowered(looping, &[Val::I64])), 0);
        let replaced = vec![
            get,
            call(),
            Ins::Op(I::LocalSet(0)),
            Ins::Op(I::LocalGet(1)),
        ];
        assert_eq!(jumps(&lowered(replaced, &[Val::I64])), 0);
        // A callee of another result type.
        assert_eq!(jumps(&lowered(vec![get, call()], &[Val::I32])), 0);
        assert_eq!(jumps(&lowered(vec![get, call()], &[])), 0);
    }

    #[test]
    fn the_frame_is_given_back_before_the_jump() {
        let m = Module::default();
        let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
        let base = f.local(Val::I32);
        f.global_get(Global::Stack);
        f.i32(16);
        f.op(I::I32Sub);
        f.set(base);
        f.get(base);
        f.global_set(Global::Stack);
        f.get(0);
        let callee = f.intern(Sym::Inst(hd_base::Hash128(7)));
        f.body.push(Ins::Call(callee, MARKED));
        let restore = f.body.len();
        f.get(base);
        f.i32(16);
        f.op(I::I32Add);
        f.global_set(Global::Stack);
        let body = f.body.clone();
        lower(&mut f, SymId(u32::MAX), &|_| Some(vec![Val::I64]));
        // The restore moves before the jump, which ends the body.
        let mut want = body[..restore - 1].to_vec();
        want.extend_from_slice(&body[restore..]);
        want.push(Ins::Call(callee, MARKED));
        assert_eq!(format!("{:?}", f.body), format!("{want:?}"));
    }

    /// Lowers `body` as function `SymId(0)`, of one `i64` parameter and
    /// result, whose marked calls are of itself.
    fn looped(body: Vec<Ins>) -> Vec<Ins> {
        let m = Module::default();
        let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
        f.body = body;
        lower(&mut f, SymId(0), &|_| Some(vec![Val::I64]));
        f.body
    }

    fn calls(body: &[Ins]) -> usize {
        body.iter().filter(|i| matches!(i, Ins::Call(..))).count()
    }

    #[test]
    fn a_call_of_itself_that_only_adds_jumps_back_with_an_accumulator() {
        // `n + f(n - 1)`.
        let get = Ins::Op(I::LocalGet(0));
        let body = vec![
            get,
            get,
            Ins::Op(I::I64Const(1)),
            Ins::Op(I::I64Sub),
            call(),
            Ins::Op(I::I64Add),
        ];
        let result = BlockType::Result(wasm_encoder::ValType::I64);
        let want = vec![
            Ins::Op(I::Block(result)),
            Ins::Op(I::Loop(result)),
            get,
            get,
            Ins::Op(I::I64Const(1)),
            Ins::Op(I::I64Sub),
            Ins::Op(I::LocalSet(0)),
            Ins::Op(I::LocalGet(1)),
            Ins::Op(I::I64Add),
            Ins::Op(I::LocalSet(1)),
            Ins::Op(I::Br(0)),
            Ins::Op(I::End),
            Ins::Op(I::End),
            Ins::Op(I::LocalGet(1)),
            Ins::Op(I::I64Add),
        ];
        assert_eq!(format!("{:?}", looped(body)), format!("{want:?}"));
        // `f(n - 1) + n * 2`: the operand read after the call is computed
        // before the parameter changes, from a spare local.
        let body = vec![
            get,
            Ins::Op(I::I64Const(1)),
            Ins::Op(I::I64Sub),
            call(),
            get,
            Ins::Op(I::I64Const(2)),
            Ins::Op(I::I64Mul),
            Ins::Op(I::I64Add),
            Ins::Op(I::Return),
        ];
        let out = looped(body);
        assert_eq!(calls(&out), 0);
        let set = out
            .iter()
            .position(|i| matches!(i, Ins::Op(I::LocalSet(0))));
        let mul = out.iter().position(|i| matches!(i, Ins::Op(I::I64Mul)));
        assert!(mul < set, "{out:?}");
    }

    #[test]
    fn a_call_of_itself_whose_result_is_not_only_added_stays_a_call() {
        let get = Ins::Op(I::LocalGet(0));
        // `2 * f(n)`; `f(n) + g(n)`, whose other call would move before
        // the next turn; `f(n) + f(n)`.
        for after in [
            vec![Ins::Op(I::I64Const(2)), Ins::Op(I::I64Mul)],
            vec![
                get,
                Ins::Call(SymId(5), Site::default()),
                Ins::Op(I::I64Add),
            ],
            vec![
                Ins::Op(I::LocalTee(1)),
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::I64Add),
            ],
        ] {
            let mut body = vec![get, call()];
            body.extend(after);
            let out = looped(body);
            assert!(
                !out.iter().any(|i| matches!(i, Ins::Op(I::Loop(_)))),
                "{out:?}"
            );
        }
        // Another function's call that only adds.
        let out = lowered(vec![get, get, call(), Ins::Op(I::I64Add)], &[Val::I64]);
        assert_eq!(calls(&out), 1);
    }

    #[test]
    fn every_way_out_of_an_accumulating_function_adds_the_sum() {
        // `if n: return g(n)` then `1 + f(n - 1)`: `g`'s call stays a call,
        // since its result gets the sum added; the `return` adds it.
        let get = Ins::Op(I::LocalGet(0));
        let other = Ins::Call(SymId(5), MARKED);
        let body = vec![
            get,
            Ins::Op(I::I32WrapI64),
            Ins::Op(I::If(BlockType::Empty)),
            get,
            other,
            Ins::Op(I::Return),
            Ins::Op(I::End),
            Ins::Op(I::I64Const(1)),
            get,
            call(),
            Ins::Op(I::I64Add),
        ];
        let out = looped(body);
        assert_eq!(jumps(&out), 0, "{out:?}");
        let ret = out.iter().position(|i| matches!(i, Ins::Op(I::Return)));
        assert!(matches!(
            ret.map(|r| &out[r - 2..r]),
            Some([Ins::Op(I::LocalGet(1)), Ins::Op(I::I64Add)])
        ));
    }

    #[test]
    fn a_jump_back_gives_the_frame_back_and_resets_unset_locals() {
        let m = Module::default();
        let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
        let base = f.local(Val::I32);
        let late = f.local(Val::I64);
        f.global_get(Global::Stack);
        f.i32(16);
        f.op(I::I32Sub);
        f.set(base);
        f.get(base);
        f.global_set(Global::Stack);
        // `late` is read before any set: each turn starts it at zero.
        f.get(late);
        f.op(I::Drop);
        f.get(0);
        f.body.push(Ins::Call(SymId(0), MARKED));
        f.get(base);
        f.i32(16);
        f.op(I::I32Add);
        f.global_set(Global::Stack);
        lower(&mut f, SymId(0), &|_| Some(vec![Val::I64]));
        let b = &f.body;
        assert!(matches!(b[0], Ins::Op(I::Loop(_))), "{b:?}");
        assert!(matches!(b[1..3], [Ins::Op(I::I64Const(0)), Ins::Op(I::LocalSet(l))] if l == late));
        let br = b
            .iter()
            .position(|i| matches!(i, Ins::Op(I::Br(0))))
            .unwrap_or(0);
        assert!(
            matches!(b[br - 1], Ins::GlobalSet(_)),
            "the restore moves before the jump: {b:?}"
        );
        assert_eq!(calls(b), 0);
    }

    #[test]
    fn jump_back_work_is_linear_at_width_1000_and_depth_20() {
        let get = Ins::Op(I::LocalGet(0));
        let mut seen = Vec::new();
        for (width, depth) in [(1, 0), (1000, 0), (1, 20), (1000, 20)] {
            let m = Module::default();
            let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
            let first = f.local(Val::I64);
            for _ in 1..width {
                f.local(Val::I64);
            }
            let mut body = vec![Ins::Op(I::Block(BlockType::Empty)); depth];
            // Each of `width` arms: read a local not yet set, then
            // `return k + f(n - 1) + n`.
            for k in 0..width {
                let l = first + u32::try_from(k).unwrap_or(0);
                body.extend([
                    get,
                    Ins::Op(I::I32WrapI64),
                    Ins::Op(I::If(BlockType::Empty)),
                    Ins::Op(I::LocalGet(l)),
                    get,
                    Ins::Op(I::I64Sub),
                    get,
                    Ins::Op(I::I64Const(1)),
                    Ins::Op(I::I64Sub),
                    call(),
                    Ins::Op(I::I64Add),
                    get,
                    Ins::Op(I::I64Add),
                    Ins::Op(I::Return),
                    Ins::Op(I::End),
                ]);
            }
            body.extend(vec![Ins::Op(I::End); depth]);
            body.push(get);
            f.body = body;
            let n = f.body.len();
            let ((), work) = hd_wasm::work::count_tail_loops(|| {
                lower(&mut f, SymId(0), &|_| Some(vec![Val::I64]));
            });
            assert_eq!(calls(&f.body), 0);
            assert!(work <= 8 * n as u64, "{width} x {depth}: {work} for {n}");
            assert!(
                f.body.len() <= 3 * n,
                "{width} x {depth}: {} for {n}",
                f.body.len()
            );
            seen.push(work);
        }
        assert!(seen.iter().all(|&w| w > 0));
    }

    #[test]
    fn a_result_kept_in_many_locals_passes_through_in_linear_work_at_width_1000() {
        // `w` results of a marked call kept in `w` locals and read back in
        // reverse: one pass-through run, which the call's jump drops.
        let mut seen = Vec::new();
        for width in [1usize, 10, 100, 1000] {
            let m = Module::default();
            let results = vec![Val::I64; width];
            let mut f = m.func("f", vec![Val::I64], results.clone());
            let first = f.local(Val::I64);
            for _ in 1..width {
                f.local(Val::I64);
            }
            let local = |k: usize| first + u32::try_from(k).unwrap_or(0);
            let mut body = vec![Ins::Op(I::LocalGet(0)), call()];
            body.extend((0..width).map(|k| Ins::Op(I::LocalSet(local(k)))));
            body.extend((0..width).rev().map(|k| Ins::Op(I::LocalGet(local(k)))));
            f.body = body;
            let n = f.body.len();
            let ((), work) = hd_wasm::work::count_tail_loops(|| {
                lower(&mut f, SymId(1), &|_| Some(results.clone()));
            });
            assert_eq!(jumps(&f.body), 1, "{width}: {:?}", f.body);
            assert_eq!(f.body.len(), 2, "{width}: the run goes with the jump");
            assert!(work <= 8 * n as u64, "{width}: {work} for {n}");
            seen.push((n, work));
        }
        let (n0, w0) = seen[2];
        let (n1, w1) = seen[3];
        assert!(w1 * n0 as u64 <= 2 * w0 * n1 as u64, "{seen:?}");
    }
}

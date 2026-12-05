mod tests {
    use hd_wasm::testing::module::{Global, Ins, Module, Site, Sym, Val};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::tail::lower;
    use wasm_encoder::BlockType;

    const MARKED: Site = Site {
        at: None,
        tail: true,
    };

    /// Lowers `body`, in a function of one `i64` result whose marked
    /// calls return `callee`, and gives the body back.
    fn lowered(body: Vec<Ins>, callee: &[Val]) -> Vec<Ins> {
        let m = Module::default();
        let mut f = m.func("f", vec![Val::I64], vec![Val::I64]);
        f.body = body;
        lower(&mut f, &|_| Some(callee.to_vec()));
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
        lower(&mut f, &|_| Some(vec![Val::I64]));
        // The restore moves before the jump, which ends the body.
        let mut want = body[..restore - 1].to_vec();
        want.extend_from_slice(&body[restore..]);
        want.push(Ins::Call(callee, MARKED));
        assert_eq!(format!("{:?}", f.body), format!("{want:?}"));
    }
}

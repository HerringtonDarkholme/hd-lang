mod tests {
    use hd_wasm::testing::module::{Func, Global, Ins, Site, SymId, Val};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::shrink_wrap::*;
    use wasm_encoder::BlockType::Empty;
    use wasm_encoder::MemArg;

    const SIZE: i32 = 32;
    /// The panic helper takes nothing; `CALL` takes two and gives one.
    const PANIC: SymId = SymId(0);
    const CALL: SymId = SymId(1);
    const WORD: MemArg = MemArg {
        offset: 0,
        align: 2,
        memory_index: 0,
    };

    fn arity() -> Vec<Option<(usize, usize)>> {
        vec![Some((0, 0)), Some((2, 1))]
    }

    /// A function of two `i32` parameters and `locals` locals whose frame
    /// base is local 2.
    fn function(locals: usize) -> Func {
        let mut f = hd_wasm::testing::module::Module::default().func(
            "frame",
            vec![Val::I32, Val::I32],
            vec![],
        );
        f.locals = vec![Val::I32; locals];
        f
    }

    fn ops(ops: &[I]) -> Vec<Ins> {
        ops.iter().copied().map(Ins::Op).collect()
    }

    fn enter(f: &Func) -> Vec<Ins> {
        let top = f.intern_global(Global::Stack);
        let limit = f.intern_global(Global::StackLimit);
        let mut out = vec![Ins::GlobalGet(top), Ins::GlobalGet(limit)];
        out.extend(ops(&[
            I::I32Sub,
            I::I32Const(SIZE),
            I::I32LtU,
            I::If(Empty),
        ]));
        out.push(Ins::Call(PANIC, Site::default()));
        out.extend(ops(&[I::Unreachable, I::End]));
        out.push(Ins::GlobalGet(top));
        out.extend(ops(&[I::I32Const(SIZE), I::I32Sub, I::LocalTee(2)]));
        out.push(Ins::GlobalSet(top));
        out
    }

    fn restore(f: &Func) -> Vec<Ins> {
        let mut out = ops(&[I::LocalGet(2), I::I32Const(SIZE), I::I32Add]);
        out.push(Ins::GlobalSet(f.intern_global(Global::Stack)));
        out
    }

    /// A store of parameter 1 into the frame's first word.
    fn use_frame() -> Vec<Ins> {
        ops(&[I::LocalGet(2), I::LocalGet(1), I::I32Store(WORD)])
    }

    /// `prologue; body; restore`, with origins.
    fn framed(f: &mut Func, body: Vec<Ins>) {
        let mut all = enter(f);
        all.extend(body);
        all.extend(restore(f));
        f.origins = Some((0..all.len()).map(|k| u32::try_from(k).ok()).collect());
        f.body = all;
    }

    fn shrink(f: &mut Func) -> bool {
        run(f, &arity())
    }

    fn text(body: &[Ins]) -> String {
        format!("{body:?}")
    }

    fn restores(f: &Func) -> usize {
        let stack = f.intern_global(Global::Stack);
        f.body
            .iter()
            .filter(|i| matches!(i, Ins::GlobalSet(g) if *g == stack))
            .count()
    }

    #[test]
    fn a_frame_used_only_in_a_conditional_loop_is_reserved_under_its_if() {
        let mut f = function(1);
        let mut body = ops(&[I::LocalGet(0), I::If(Empty), I::Loop(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(0), I::BrIf(0), I::End, I::End]));
        framed(&mut f, body);
        assert!(shrink(&mut f));
        let mut want = ops(&[I::LocalGet(0), I::If(Empty)]);
        want.extend(enter(&f));
        want.push(Ins::Op(I::Loop(Empty)));
        want.extend(use_frame());
        want.extend(ops(&[I::LocalGet(0), I::BrIf(0), I::End]));
        want.extend(restore(&f));
        want.push(Ins::Op(I::End));
        assert_eq!(text(&f.body), text(&want));
        assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
    }

    #[test]
    fn a_frame_used_on_two_arms_covers_the_whole_if() {
        let mut f = function(1);
        let mut body = ops(&[I::Block(Empty), I::LocalGet(0), I::BrIf(0)]);
        body.extend(ops(&[I::LocalGet(1), I::If(Empty)]));
        body.extend(use_frame());
        body.push(Ins::Op(I::Else));
        body.extend(use_frame());
        body.extend(ops(&[I::End, I::End]));
        framed(&mut f, body);
        assert!(shrink(&mut f));
        // From the `if`'s condition, the first empty-stack point.
        let mut want = ops(&[I::Block(Empty), I::LocalGet(0), I::BrIf(0)]);
        want.extend(enter(&f));
        want.extend(ops(&[I::LocalGet(1), I::If(Empty)]));
        want.extend(use_frame());
        want.push(Ins::Op(I::Else));
        want.extend(use_frame());
        want.push(Ins::Op(I::End));
        want.extend(restore(&f));
        want.push(Ins::Op(I::End));
        assert_eq!(text(&f.body), text(&want));
    }

    #[test]
    fn an_early_return_in_the_region_keeps_its_restore() {
        let mut f = function(1);
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::If(Empty)]));
        body.extend(restore(&f));
        body.extend(ops(&[I::Return, I::End]));
        body.extend(use_frame());
        body.push(Ins::Op(I::End));
        framed(&mut f, body);
        assert!(shrink(&mut f));
        let mut want = ops(&[I::LocalGet(0), I::If(Empty)]);
        want.extend(enter(&f));
        want.extend(use_frame());
        want.extend(ops(&[I::LocalGet(1), I::If(Empty)]));
        want.extend(restore(&f));
        want.extend(ops(&[I::Return, I::End]));
        want.extend(use_frame());
        want.extend(restore(&f));
        want.push(Ins::Op(I::End));
        assert_eq!(text(&f.body), text(&want));
    }

    #[test]
    fn an_early_return_before_the_region_loses_its_restore() {
        let mut f = function(1);
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(restore(&f));
        body.extend(ops(&[I::Return, I::End]));
        body.extend(use_frame());
        framed(&mut f, body);
        assert!(shrink(&mut f));
        let mut want = ops(&[I::LocalGet(0), I::If(Empty), I::Return, I::End]);
        want.extend(enter(&f));
        want.extend(use_frame());
        want.extend(restore(&f));
        assert_eq!(text(&f.body), text(&want));
        assert_eq!(restores(&f), 2);
    }

    /// `if p0: <frame use>; tail`, the frame's address flowing as `tail`
    /// shows.
    fn escape(f: &mut Func, inside: &[I], after: &[I]) -> bool {
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(inside));
        body.push(Ins::Op(I::End));
        body.extend(ops(after));
        framed(f, body);
        let before = text(&f.body);
        let changed = shrink(f);
        assert_eq!(changed, text(&f.body) != before);
        changed
    }

    #[test]
    fn a_frame_address_read_after_the_region_keeps_the_frame() {
        let mut f = function(2);
        let inside = [I::LocalGet(2), I::I32Const(8), I::I32Add, I::LocalSet(3)];
        assert!(!escape(&mut f, &inside, &[I::LocalGet(3), I::Drop]));
    }

    #[test]
    fn a_frame_address_stored_outside_the_frame_keeps_the_frame() {
        let mut f = function(1);
        let inside = [I::LocalGet(1), I::LocalGet(2), I::I32Store(WORD)];
        assert!(!escape(&mut f, &inside, &[]));
    }

    #[test]
    fn a_frame_address_a_call_gives_back_keeps_the_frame() {
        let mut f = function(2);
        // `call(p1, base)`, its result kept past the region.
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::LocalGet(2)]));
        body.push(Ins::Call(CALL, Site::default()));
        body.extend(ops(&[I::LocalSet(3), I::End, I::LocalGet(3), I::Drop]));
        framed(&mut f, body);
        assert!(!shrink(&mut f));
    }

    #[test]
    fn a_call_result_kept_in_an_i64_local_is_no_frame_address() {
        let mut f = function(2);
        f.locals[1] = Val::I64;
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::LocalGet(2)]));
        body.push(Ins::Call(CALL, Site::default()));
        body.extend(ops(&[I::LocalSet(3), I::End, I::LocalGet(3), I::Drop]));
        framed(&mut f, body);
        assert!(shrink(&mut f));
    }

    #[test]
    fn a_call_argument_beside_a_frame_address_may_be_read_after() {
        let mut f = function(2);
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::LocalGet(2)]));
        body.push(Ins::Call(CALL, Site::default()));
        body.extend(ops(&[I::Drop, I::End, I::LocalGet(1), I::Drop]));
        framed(&mut f, body);
        assert!(shrink(&mut f));
    }

    #[test]
    fn a_frame_address_returned_keeps_the_frame() {
        let mut f = function(1);
        f.results = vec![Val::I32];
        let mut body = ops(&[I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.push(Ins::Op(I::LocalGet(2)));
        body.extend(restore(&f));
        body.extend(ops(&[I::Return, I::End, I::I32Const(0)]));
        let mut all = enter(&f);
        all.extend(body);
        all.extend(restore(&f));
        f.body = all;
        assert!(!shrink(&mut f));
    }

    #[test]
    fn a_br_out_of_the_region_gives_the_frame_back_first() {
        let mut f = function(1);
        let mut body = ops(&[I::Block(Empty), I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::If(Empty), I::Br(2), I::End]));
        body.extend(use_frame());
        body.extend(ops(&[I::End, I::End]));
        framed(&mut f, body);
        assert!(shrink(&mut f));
        let mut want = ops(&[I::Block(Empty), I::LocalGet(0), I::If(Empty)]);
        want.extend(enter(&f));
        want.extend(use_frame());
        want.extend(ops(&[I::LocalGet(1), I::If(Empty)]));
        want.extend(restore(&f));
        want.extend(ops(&[I::Br(2), I::End]));
        want.extend(use_frame());
        want.extend(restore(&f));
        want.extend(ops(&[I::End, I::End]));
        assert_eq!(text(&f.body), text(&want));
    }

    #[test]
    fn a_conditional_branch_out_of_the_region_keeps_the_frame() {
        let mut f = function(1);
        let mut body = ops(&[I::Block(Empty), I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::LocalGet(1), I::BrIf(1)]));
        body.extend(use_frame());
        body.extend(ops(&[I::End, I::End]));
        framed(&mut f, body);
        assert!(!shrink(&mut f));
    }

    #[test]
    fn a_frame_every_path_uses_stays_at_entry() {
        let mut f = function(1);
        let mut body = ops(&[I::Block(Empty), I::LocalGet(0), I::BrIf(0), I::End]);
        body.extend(use_frame());
        framed(&mut f, body);
        assert!(!shrink(&mut f));
    }

    #[test]
    fn a_frame_used_in_a_loop_every_path_runs_stays_at_entry() {
        let mut f = function(1);
        let mut body = ops(&[I::Loop(Empty), I::LocalGet(0), I::If(Empty)]);
        body.extend(use_frame());
        body.extend(ops(&[I::End, I::LocalGet(1), I::BrIf(0), I::End]));
        framed(&mut f, body);
        assert!(!shrink(&mut f));
    }

    /// Cost: a body of `width` skipping blocks before a region `depth`
    /// `if`s deep is read in a constant number of passes.
    #[test]
    fn shrink_wrapping_is_linear_at_width_1000_depth_20() {
        let mut baseline = 0;
        for width in [100usize, 1000] {
            let mut f = function(1);
            let mut body = Vec::new();
            for _ in 0..width {
                body.extend(ops(&[I::Block(Empty), I::LocalGet(0), I::BrIf(0), I::End]));
            }
            for _ in 0..20 {
                body.extend(ops(&[I::LocalGet(0), I::If(Empty)]));
            }
            for _ in 0..width {
                body.extend(use_frame());
            }
            for _ in 0..20 {
                body.push(Ins::Op(I::End));
            }
            framed(&mut f, body);
            let size = f.body.len() as u64;
            let mut work = 0u64;
            let (changed, moved) =
                hd_wasm::work::count_shrink_wraps(|| rewrite(&mut f, &arity(), &mut || work += 1));
            assert!(changed);
            assert_eq!(moved, 1);
            assert!(work <= 8 * size, "{width}: {work} for {size} instructions");
            if width == 100 {
                baseline = work;
            } else {
                assert!(work <= 10 * baseline + baseline / 10);
            }
        }
    }
}

mod tests {
    use hd_wasm::testing::module::{Func, HEAP, Ins, Site, Sym, Symbols, Val, mem};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::buried::run;
    use hd_wasm::testing::rt::Helper;

    fn function(symbols: &Symbols, locals: usize, body: Vec<Ins>) -> Func {
        let mut f =
            hd_wasm::testing::module::Module::default().func("buried", vec![Val::I32], vec![]);
        f.symbols = symbols.clone();
        f.locals = vec![Val::I32; locals];
        f.origins = Some(
            (0..body.len())
                .map(|k| Some(u32::try_from(k).unwrap()))
                .collect(),
        );
        f.body = body;
        f
    }

    fn load(base: u32, offset: u64) -> [Ins; 2] {
        [
            Ins::Op(I::LocalGet(base)),
            Ins::Op(I::I32Load(mem(HEAP, offset, 2))),
        ]
    }

    /// A struct read's leaves: five loads, the last one set, four dropped
    /// under the set. Only the set's load stays.
    fn leaves(base: u32, into: u32) -> Vec<Ins> {
        let mut body: Vec<Ins> = (0..5).flat_map(|k| load(base, 8 * k)).collect();
        body.push(Ins::Op(I::LocalSet(into)));
        body.extend(std::iter::repeat_n(Ins::Op(I::Drop), 4));
        body
    }

    fn arity(symbols: &Symbols) -> hd_wasm::testing::opt::Arity {
        symbols.call_arities(&[])
    }

    #[test]
    fn a_buried_dropped_load_goes_with_its_address() {
        let symbols = Symbols::default();
        let mut f = function(&symbols, 1, leaves(0, 1));
        assert!(run(&mut f, &arity(&symbols), || {}));
        let kept: Vec<Ins> = load(0, 32)
            .into_iter()
            .chain([Ins::Op(I::LocalSet(1))])
            .collect();
        assert_eq!(format!("{:?}", f.body), format!("{kept:?}"));
        assert_eq!(f.origins, Some(vec![Some(8), Some(9), Some(10)]));
    }

    /// A panic guard between a load and its `drop` touches no local and
    /// leaves the stack as it found it: the load goes, its guard stays.
    /// Any other block ends the run, and the load stays.
    #[test]
    fn a_dropped_load_goes_across_a_panic_guard() {
        let symbols = Symbols::default();
        let panic = Ins::Call(symbols.intern(Sym::Helper(Helper::Alloc)), Site::default());
        let guard = |bt| {
            vec![
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::I32Eqz),
                Ins::Op(bt),
                Ins::Op(I::I32Const(8)),
                panic,
                Ins::Op(I::Unreachable),
                Ins::Op(I::End),
            ]
        };
        let mut body: Vec<Ins> = load(0, 8).into();
        body.extend(guard(I::If(wasm_encoder::BlockType::Empty)));
        body.push(Ins::Op(I::Drop));
        let mut f = function(&symbols, 0, body);
        assert!(run(&mut f, &arity(&symbols), || {}));
        assert_eq!(
            format!("{:?}", f.body),
            format!("{:?}", guard(I::If(wasm_encoder::BlockType::Empty)))
        );
        // The same arm as a `block`: no guard.
        let mut body: Vec<Ins> = load(0, 8).into();
        body.extend(
            guard(I::Block(wasm_encoder::BlockType::Empty))[2..]
                .iter()
                .copied(),
        );
        body.push(Ins::Op(I::Drop));
        let mut f = function(&symbols, 0, body);
        assert!(!run(&mut f, &arity(&symbols), || {}));
    }

    /// A call's result is no inert value: the drop of a load it took
    /// stays a drop of the call, and a count's operand stays loaded.
    #[test]
    fn a_call_and_its_loaded_operand_stay() {
        let symbols = Symbols::default();
        let retain = Ins::Call(symbols.intern(Sym::Helper(Helper::Alloc)), Site::default());
        let mut body: Vec<Ins> = load(0, 0).into();
        body.push(retain);
        body.extend(load(0, 8));
        body.push(Ins::Op(I::LocalSet(1)));
        body.push(Ins::Op(I::Drop));
        let mut f = function(&symbols, 1, body.clone());
        assert!(!run(&mut f, &arity(&symbols), || {}));
        assert_eq!(format!("{:?}", f.body), format!("{body:?}"));
    }

    /// A trapping operation, a write and control keep what they take:
    /// a division may trap, a tee writes, and an `if` begins a new run.
    #[test]
    fn a_division_a_tee_and_control_keep_their_values() {
        let symbols = Symbols::default();
        let empty = wasm_encoder::BlockType::Empty;
        let bodies = [
            vec![
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::I32DivU),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::LocalSet(1)),
                Ins::Op(I::Drop),
            ],
            vec![
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::LocalTee(1)),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::LocalSet(1)),
                Ins::Op(I::Drop),
            ],
            vec![
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::If(empty)),
                Ins::Op(I::End),
                Ins::Op(I::Drop),
            ],
        ];
        for body in bodies {
            let mut f = function(&symbols, 1, body.clone());
            assert!(!run(&mut f, &arity(&symbols), || {}));
            assert_eq!(format!("{:?}", f.body), format!("{body:?}"));
        }
    }

    /// A local whose last read is a dropped value goes with its sets: the
    /// load set into it goes too, across a control boundary.
    #[test]
    fn a_local_whose_last_read_goes_takes_its_sets() {
        let symbols = Symbols::default();
        let empty = wasm_encoder::BlockType::Empty;
        let mut body: Vec<Ins> = load(0, 0).into();
        body.push(Ins::Op(I::LocalSet(1)));
        body.push(Ins::Op(I::Block(empty)));
        body.push(Ins::Op(I::LocalGet(1)));
        body.push(Ins::Op(I::LocalGet(0)));
        body.push(Ins::Op(I::LocalSet(2)));
        body.push(Ins::Op(I::Drop));
        body.push(Ins::Op(I::End));
        let mut f = function(&symbols, 2, body);
        assert!(run(&mut f, &arity(&symbols), || {}));
        let kept = [
            Ins::Op(I::Block(empty)),
            Ins::Op(I::LocalGet(0)),
            Ins::Op(I::LocalSet(2)),
            Ins::Op(I::End),
        ];
        assert_eq!(format!("{:?}", f.body), format!("{kept:?}"));
    }

    /// The pass is linear: work per instruction stays flat as a body of
    /// struct reads grows tenfold, and as one straight-line run grows.
    #[test]
    fn the_work_is_linear_in_the_body() {
        let symbols = Symbols::default();
        let work = |reads: u32| {
            let body: Vec<Ins> = (0..reads).flat_map(|k| leaves(0, 1 + k)).collect();
            let len = body.len();
            let mut f = function(&symbols, reads as usize, body);
            let mut units = 0usize;
            assert!(run(&mut f, &arity(&symbols), || units += 1));
            assert_eq!(f.body.len(), 3 * reads as usize);
            (units, len)
        };
        let (small, small_len) = work(100);
        let (large, large_len) = work(1000);
        assert_eq!(large_len, 10 * small_len);
        assert!(
            large <= 10 * small,
            "{small} units for 100 reads, {large} for 1000"
        );
        assert!(
            large <= 5 * large_len,
            "{large} units for {large_len} instructions"
        );
        // One run whose drops reach back over every load: a deep stack.
        let deep = |n: usize| {
            let mut body: Vec<Ins> = (0..n).flat_map(|k| load(0, 8 * k as u64)).collect();
            body.extend(std::iter::repeat_n(Ins::Op(I::Drop), n));
            let len = body.len();
            let mut f = function(&symbols, 0, body);
            let mut units = 0usize;
            assert!(run(&mut f, &arity(&symbols), || units += 1));
            assert!(f.body.is_empty());
            (units, len)
        };
        let (shallow, _) = deep(100);
        let (wide, wide_len) = deep(1000);
        assert!(
            wide <= 10 * shallow,
            "{shallow} units for 100 loads, {wide} for 1000"
        );
        assert!(
            wide <= 5 * wide_len,
            "{wide} units for {wide_len} instructions"
        );
    }
}

//! Rule 24 (#2926): a tag that a condition picks and a branch then tests
//! is the condition's branch.

mod tests {
    use hd_wasm::testing::module::{Func, Ins, Module, Val};
    use hd_wasm::testing::op::Op as I;
    use hd_wasm::testing::opt::threads::{SHARED, run};
    use hd_wasm::testing::opt::{ifs, shapes};
    use wasm_encoder::BlockType::{self, Empty};

    fn func(locals: usize, body: Vec<I>) -> Func {
        let mut f = Module::default().func("threads", vec![Val::I32], vec![]);
        f.locals = vec![Val::I32; locals];
        f.body = body.into_iter().map(Ins::Op).collect();
        f
    }

    fn validate(f: &Func) {
        use wasm_encoder::{CodeSection, Function, FunctionSection, Module, TypeSection, ValType};
        let mut types = TypeSection::new();
        types.ty().function(vec![ValType::I32; f.params.len()], []);
        let mut functions = FunctionSection::new();
        functions.function(0);
        let mut code =
            Function::new_with_locals_types(std::iter::repeat_n(ValType::I32, f.locals.len()));
        for ins in &f.body {
            if let Ins::Op(op) = ins {
                code.instruction(&op.to_wasm(&f.labels));
            }
        }
        code.instruction(&wasm_encoder::Instruction::End);
        let mut codes = CodeSection::new();
        codes.function(&code);
        let mut module = Module::new();
        module.section(&types).section(&functions).section(&codes);
        let validation = wasmparser::Validator::new().validate_all(&module.finish());
        assert!(validation.is_ok(), "{:?}", validation.err());
    }

    /// `if inner; 1 -> x else 0 -> x end; R; block; x == 0 ? exit; ...`.
    fn site(x: u32, inner: Vec<I>, shared: Vec<I>) -> Vec<I> {
        let mut v = vec![I::LocalGet(0), I::If(Empty)];
        v.extend(inner);
        v.extend([
            I::I32Const(1),
            I::LocalSet(x),
            I::Else,
            I::I32Const(0),
            I::LocalSet(x),
            I::End,
        ]);
        v.extend(shared);
        v.extend([
            I::Block(Empty),
            I::LocalGet(x),
            I::I32Eqz,
            I::BrIf(0),
            I::LocalGet(0),
            I::Drop,
            I::End,
        ]);
        v
    }

    fn rewrites(f: &mut Func) -> bool {
        let sites = ifs(f);
        run(f, &sites, &vec![])
    }

    fn tests_left(f: &Func) -> usize {
        f.body
            .iter()
            .filter(|i| matches!(i, Ins::Op(I::I32Eqz)))
            .count()
    }

    #[test]
    fn an_arm_branches_where_its_constant_sends_the_test() {
        let mut f = func(2, site(1, vec![], vec![I::I32Const(7), I::LocalSet(2)]));
        validate(&f);
        assert!(rewrites(&mut f));
        validate(&f);
        let body: Vec<I> = f
            .body
            .iter()
            .map(|i| match i {
                Ins::Op(op) => *op,
                _ => unreachable!("plain instructions only"),
            })
            .collect();
        // The `else` arm, whose 0 the test took, runs `R` and branches
        // out of the block; the `then` arm runs `R` and falls through.
        let expected = [
            I::Block(Empty),
            I::LocalGet(0),
            I::If(Empty),
            I::I32Const(1),
            I::LocalSet(1),
            I::I32Const(7),
            I::LocalSet(2),
            I::Else,
            I::I32Const(0),
            I::LocalSet(1),
            I::I32Const(7),
            I::LocalSet(2),
            I::Br(1),
            I::End,
            I::LocalGet(0),
            I::Drop,
            I::End,
        ];
        assert_eq!(format!("{body:?}"), format!("{expected:?}"));
        assert!(!rewrites(&mut f));
    }

    /// An `if (result i32)` whose value `R` takes into the tested local
    /// becomes void, each arm taking its own value.
    #[test]
    fn a_value_the_shared_run_takes_moves_into_each_arm() {
        let i32 = BlockType::Result(wasm_encoder::ValType::I32);
        let mut f = func(
            1,
            vec![
                I::LocalGet(0),
                I::If(i32),
                I::I32Const(0),
                I::Else,
                I::I32Const(1),
                I::End,
                I::LocalSet(1),
                I::Block(Empty),
                I::LocalGet(1),
                I::BrIf(0),
                I::LocalGet(0),
                I::Drop,
                I::End,
            ],
        );
        validate(&f);
        assert!(rewrites(&mut f));
        validate(&f);
        assert!(f.body.iter().any(|i| matches!(i, Ins::Op(I::If(Empty)))));
        assert!(!f.body.iter().any(|i| matches!(i, Ins::Op(I::BrIf(_)))));
    }

    /// A `br_table` on the tag sends each arm to its constant's entry.
    #[test]
    fn a_table_on_the_tag_sends_each_arm_to_its_entry() {
        let mut f = func(1, vec![]);
        let table = f.intern_labels(vec![0, 1]);
        f.body = [
            I::LocalGet(0),
            I::If(Empty),
            I::I32Const(1),
            I::LocalSet(1),
            I::Else,
            I::I32Const(0),
            I::LocalSet(1),
            I::End,
            I::Block(Empty),
            I::Block(Empty),
            I::LocalGet(1),
            I::BrTable(table, 1),
            I::End,
            I::LocalGet(0),
            I::Drop,
            I::End,
        ]
        .into_iter()
        .map(Ins::Op)
        .collect();
        validate(&f);
        assert!(rewrites(&mut f));
        validate(&f);
        let branches: Vec<String> = f
            .body
            .iter()
            .filter_map(|i| match i {
                Ins::Op(op @ (I::Br(_) | I::BrTable(..))) => Some(format!("{op:?}")),
                _ => None,
            })
            .collect();
        // Inside the `if` in both blocks: 1 leaves both, 0 the inner one.
        assert_eq!(branches, ["Br(2)", "Br(1)"]);
    }

    /// The tag stays where the rule cannot see every value it holds at
    /// the test: another write, an arm of no constant, a run past
    /// [`SHARED`] or one that writes the tag, and a branch to the `if`.
    #[test]
    fn a_tag_the_arms_do_not_decide_stays_tested() {
        let stays = |body: Vec<I>, locals: usize| {
            let mut f = func(locals, body);
            validate(&f);
            assert!(!rewrites(&mut f));
        };
        // Another write of the tag.
        let mut body = vec![I::I32Const(1), I::LocalSet(1)];
        body.extend(site(1, vec![], vec![]));
        stays(body, 1);
        // An arm that writes a value no constant gives.
        let mut body = site(1, vec![], vec![]);
        body[2] = I::LocalGet(0);
        stays(body, 1);
        // A shared run one past the limit, and one that writes the tag.
        let long: Vec<I> = (0..=SHARED / 2)
            .flat_map(|_| [I::I32Const(7), I::LocalSet(2)])
            .collect();
        stays(site(1, vec![], long), 2);
        stays(site(1, vec![], vec![I::I32Const(1), I::LocalSet(1)]), 1);
        // A branch from the arm to its own `if`.
        stays(site(1, vec![I::LocalGet(0), I::BrIf(0)], vec![]), 1);
    }

    /// Cost: each round is linear in the body, and a site nested in
    /// another's arm waits one round, so `shapes` does work in width
    /// times depth times the site's size: no more per site at width 1000
    /// than at width 100.
    #[test]
    fn threading_is_linear_at_width_1000_and_depth_20() {
        let body = |width: usize, depth: u32| {
            let mut out = Vec::new();
            let mut x = 1;
            for _ in 0..width {
                let mut inner = Vec::new();
                for _ in 0..depth {
                    inner = site(x, inner, vec![]);
                    x += 1;
                }
                out.extend(inner);
            }
            (out, x as usize - 1)
        };
        let mut per_site = Vec::new();
        for (width, depth) in [(100usize, 20u32), (1000, 20)] {
            let (code, locals) = body(width, depth);
            let mut f = func(locals, code);
            let size = f.body.len() as u64;
            let (changed, work) = hd_wasm::work::count_control(|| shapes(&mut f, 1, &vec![]));
            assert!(changed);
            assert_eq!(tests_left(&f), 0, "{width} x {depth}");
            validate(&f);
            // One round per level of nesting, each a few passes.
            assert!(
                work <= 8 * u64::from(depth + 1) * size,
                "{width} x {depth}: {work} for {size} instructions"
            );
            per_site.push(work / width as u64);
        }
        assert!(per_site[1] <= per_site[0] + per_site[0] / 10);
    }
}

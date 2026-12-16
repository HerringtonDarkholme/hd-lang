pub(super) mod tests {
    use hd_wasm::testing::opt::bounds::*;

    use hd_wasm::testing::module::{Func, Ins};
    use hd_wasm::testing::op::Op as I;
    use wasm_encoder::BlockType::Empty;

    use hd_base::Hash128;
    use hd_wasm::testing::module::{Module, Sym, Val};
    use std::io::Write;

    fn scan(last_offset: i32, escape: bool, table: bool) -> Func {
        let mut f = Module::default().func("scan", vec![Val::I32; 4], vec![Val::I32; 2]);
        f.locals = vec![Val::I32; 2];
        f.op(I::I32Const(-1));
        f.op(I::LocalSet(4));
        if escape {
            f.op(I::Block(Empty));
        }
        f.op(I::Block(Empty));
        f.op(I::Loop(Empty));
        for op in [
            I::LocalGet(0),
            I::I32Const(4),
            I::I32Add,
            I::LocalGet(1),
            I::I32LeU,
            I::I32Eqz,
            I::BrIf(1),
        ] {
            f.op(op);
        }
        for offset in [0, 1, 2, last_offset] {
            f.op(I::LocalGet(0));
            let index = if offset == 0 {
                0
            } else {
                f.op(I::I32Const(offset));
                f.op(I::I32Add);
                f.op(I::LocalTee(5));
                5
            };
            for op in [
                I::LocalGet(2),
                I::I32GeU,
                I::If(Empty),
                I::Unreachable,
                I::End,
                I::LocalGet(index),
                I::LocalGet(3),
                I::I32Eq,
                I::If(Empty),
                I::LocalGet(index),
                I::LocalSet(4),
            ] {
                f.op(op);
            }
            let target = if escape { 3 } else { 2 };
            if table {
                f.op(I::I32Const(0));
                f.br_table(vec![target], target);
            } else {
                f.op(I::Br(target));
            }
            f.op(I::End);
        }
        for op in [
            I::LocalGet(0),
            I::I32Const(4),
            I::I32Add,
            I::LocalSet(0),
            I::Br(0),
            I::End,
            I::End,
        ] {
            f.op(op);
        }
        if escape {
            for op in [I::I32Const(99), I::LocalSet(4), I::End] {
                f.op(op);
            }
        }
        f.op(I::LocalGet(4));
        f.op(I::LocalGet(0));
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    fn wasm(f: Func) -> Vec<u8> {
        let mut module = Module::default();
        // These generated bodies have no symbolic calls or globals.
        let mut local = module.func(f.name, f.params, f.results);
        local.locals = f.locals;
        local.body = f.body;
        local.labels = f.labels;
        local.origins = f.origins;
        module.define(Sym::Inst(Hash128(1760)), local);
        module.export("scan", Sym::Inst(Hash128(1760)));
        let bytes = module.finish().expect("range test module");
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&bytes)
            .expect("valid versioned control flow");
        bytes
    }

    fn compare(base: Func) {
        let mut head = base.clone();
        assert!(run(&mut head));
        assert_eq!(head.origins.as_ref().map(Vec::len), Some(head.body.len()));
        node(
            base,
            head,
            r"
if(JSON.stringify(call(a,[0,8,1,0]))!=='[0,0]') throw Error('early exit must precede the invalid later index');
if(call(a,[0,8,1,-1])!=='trap' || call(a,[-3,5,5,0])!=='trap') throw Error('reached invalid indices must trap');
const cases = [
 [0,8,8,3], [0,8,8,-1], [4,12,12,7],
 [0,8,1,0], [0,8,1,-1], [2,3,0,-1],
 [-3,5,5,0], [-3,-1,-1,-3], [0,4,4,-1], [4,4,0,-1]
];",
        );
    }

    /// Runs `cases` (JavaScript that defines `cases` and may test `a`)
    /// against the base and head modules' `scan` exports, which must
    /// return the same value or both trap.
    pub(in crate::opt) fn node(base: Func, head: Func, cases: &str) {
        let base = wasm(base);
        let head = wasm(head);
        let script = format!(
            r"
const a = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({base:?}))).exports.scan;
const b = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({head:?}))).exports.scan;
const call = (f, args) => {{try {{ return f(...args); }} catch(e) {{ if(e instanceof WebAssembly.RuntimeError) return 'trap'; throw e; }}}};
{cases}
for (const args of cases) {{const x=call(a,args), y=call(b,args); if(JSON.stringify(x)!==JSON.stringify(y)) throw Error(JSON.stringify({{args,x,y}}));}}
console.log('ok');
"
        );
        // cost: one Node process per comparison of two fixed-size test modules.
        let mut child = hd_testkit::node::command()
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // cost: the process makes a fixed list of bounded comparisons, independent of repository size.
            .spawn()
            .expect("node");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(script.as_bytes())
            .expect("script");
        let result = child.wait_with_output().expect("range comparisons");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"ok\n");
    }

    /// The loop hd emits for `for i in 0..n: acc += xs[a * i + b]`: the
    /// header tests the counter, the body copies it to `i` and increments
    /// it first, then checks `a * i + b` against `len`. Params `n` and
    /// `len`; locals `cur` (2), `i` (3), `idx` (4) and `acc` (5). `nest`
    /// puts the check inside that many blocks of the body.
    fn counted_region(a: i32, b: i32, nest: usize, checks: usize) -> Vec<Ins> {
        let mut body = vec![I::Block(Empty), I::Loop(Empty)];
        body.extend([
            I::LocalGet(2),
            I::LocalGet(0),
            I::I32LtU,
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(2),
            I::LocalSet(3),
            I::LocalGet(2),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(2),
        ]);
        body.extend(std::iter::repeat_n(I::Block(Empty), nest));
        for k in 0..checks {
            let scale = a + i32::try_from(k).expect("small check count");
            body.extend([
                I::I32Const(scale),
                I::LocalGet(3),
                I::I32Mul,
                I::I32Const(b),
                I::I32Add,
                I::LocalTee(4),
                I::LocalGet(1),
                I::I32GeU,
                I::If(Empty),
                I::Unreachable,
                I::End,
                I::LocalGet(5),
                I::LocalGet(4),
                I::I32Add,
                I::LocalSet(5),
            ]);
        }
        body.extend(std::iter::repeat_n(I::End, nest));
        body.extend([I::Br(0), I::End, I::End]);
        body.into_iter().map(Ins::Op).collect()
    }

    fn counted(a: i32, b: i32) -> Func {
        let mut f = Module::default().func("scan", vec![Val::I32; 2], vec![Val::I32]);
        f.locals = vec![Val::I32; 4];
        f.body = counted_region(a, b, 0, 1);
        f.op(I::LocalGet(5));
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    /// The failing edge skips to a point inside the loop. Its continuation
    /// exits, while the successful edge uses the saved value and loops.
    fn guarded_copy(depth: u32, skip_check: bool) -> Func {
        let mut f = counted(1, 0);
        let original = std::mem::take(&mut f.body);
        f.origins = None;
        f.body.extend_from_slice(&original[..2]);
        f.op(I::Block(Empty));
        for _ in 0..depth {
            f.op(I::Block(Empty));
        }
        f.op(I::LocalGet(2));
        f.op(I::LocalGet(0));
        f.op(I::I32GeU);
        f.op(I::BrIf(if skip_check { depth } else { 0 }));
        f.body.extend_from_slice(&original[7..13]);
        if depth > 0 {
            f.op(I::Br(depth - 1));
        }
        for _ in 0..depth {
            f.op(I::End);
        }
        f.body.extend_from_slice(&original[13..original.len() - 4]);
        for op in [I::Br(1), I::End, I::Br(1), I::End, I::End, I::LocalGet(5)] {
            f.op(op);
        }
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    #[test]
    fn only_checks_skipped_by_the_failing_branch_are_guarded() {
        for depth in [0, 1, 4, 1000] {
            let base = guarded_copy(depth, true);
            let mut head = base.clone();
            let n = head.body.len();
            let mut work = 0;
            assert!(rewrite(&mut head, &mut || work += 1));
            assert!(
                work <= 8 * n,
                "{depth} wrappers cost {work} for {n} instructions"
            );
            if depth <= 4 {
                node(
                    base,
                    head,
                    "const cases = [[0,0],[1,0],[4,3],[4,4],[6,12],[-1,3]];",
                );
            }
            if depth > 0 {
                let mut after_join = guarded_copy(depth, false);
                assert!(!run(&mut after_join));
            }
        }
    }

    #[test]
    fn straight_line_setup_can_precede_the_split_but_the_bound_must_stay_fixed() {
        let mut f = guarded_copy(2, true);
        f.origins = None;
        // End one unrelated scope before entering the branch's scope.
        f.body.splice(
            3..3,
            [I::Block(Empty), I::LocalGet(2), I::LocalSet(3), I::End].map(Ins::Op),
        );
        let mut fast = f.clone();
        assert!(run(&mut fast));
        node(f.clone(), fast, "const cases = [[0,0],[4,3],[4,4],[6,12]];");
        let join = f.body.len() - 4;
        f.body
            .splice(join..join, [I::I32Const(9), I::LocalSet(0)].map(Ins::Op));
        assert!(!run(&mut f));
    }

    #[test]
    fn a_branch_over_a_snapshot_cannot_prove_a_later_check() {
        let mut f = guarded_copy(1, true);
        f.body
            .splice(8..8, [Ins::Op(I::LocalGet(1)), Ins::Op(I::BrIf(0))]);
        f.origins = None;
        assert!(!run(&mut f));
    }

    #[test]
    fn a_copied_affine_index_is_versioned_and_traps_where_the_original_does() {
        for (a, b) in [(1, 0), (1, 1), (2, 1), (3, 0)] {
            let mut f = counted(a, b);
            let (versioned, loops) = hd_wasm::work::count_loop_versions(|| run(&mut f));
            assert!(versioned);
            assert_eq!(loops, 1);
            assert!(
                !f.body
                    .iter()
                    .skip_while(|i| !matches!(i, Ins::Op(I::If(_))))
                    .skip(1)
                    .take_while(|i| !matches!(i, Ins::Op(I::Else)))
                    .any(|i| matches!(i, Ins::Op(I::Unreachable))),
                "the fast copy keeps no check"
            );
            let base = counted(a, b);
            let mut head = base.clone();
            assert!(run(&mut head));
            // `0x80000002` makes `a * (n - 1) + b` wrap in i32: the guard
            // must still fail, so the original loop traps at once.
            node(
                base,
                head,
                r"
const cases = [
 [0,0], [0,5], [1,0], [1,1], [5,5], [5,6], [5,11], [5,12], [6,11],
 [4,16], [5,16], [100,1000], [400,1000], [0x80000002,7], [3,-1], [-1,4]
];",
            );
        }
    }

    /// `counted(1, 0)` with an invariant flag test `if len == 0: trap`
    /// after its range check; `range` keeps the range check too.
    fn flagged(range: bool) -> Func {
        let mut f = counted(1, 0);
        let check = f
            .body
            .iter()
            .position(|i| matches!(i, Ins::Op(I::LocalTee(4))))
            .expect("range check");
        let flag = [
            I::LocalGet(1),
            I::I32Eqz,
            I::If(Empty),
            I::Unreachable,
            I::End,
        ]
        .map(Ins::Op);
        if range {
            f.body.splice(check + 6..check + 6, flag);
        } else {
            f.body[check] = Ins::Op(I::LocalSet(4));
            f.body.splice(check + 1..check + 6, flag);
        }
        f.origins = None;
        f
    }

    #[test]
    fn a_flag_test_rides_with_a_range_version_but_versions_no_loop_alone() {
        let mut alone = flagged(false);
        let before = format!("{:?}", alone.body);
        assert!(!run(&mut alone));
        assert_eq!(format!("{:?}", alone.body), before);
        let base = flagged(true);
        let mut head = base.clone();
        let (versioned, loops) = hd_wasm::work::count_loop_versions(|| run(&mut head));
        assert!(versioned);
        assert_eq!(loops, 1);
        let guard = head
            .body
            .iter()
            .position(|i| matches!(i, Ins::Op(I::If(_))))
            .expect("guard");
        assert!(
            head.body[..guard]
                .iter()
                .any(|i| matches!(i, Ins::Op(I::I32Ne))),
            "the guard tests the flag"
        );
        node(
            base,
            head,
            "const cases = [[0,0], [3,0], [3,3], [3,4], [5,2]];",
        );
    }

    /// `for i in 0..n: acc += i` checked against the length word at
    /// `base + 4`, which the function first writes when `init` is set.
    /// Params `n`, `base`, `len`, `init`; locals `cur` (4), `i` (5),
    /// `acc` (6). `store` puts a store into the loop body.
    fn loaded(store: bool) -> Func {
        let word = wasm_encoder::MemArg {
            offset: 4,
            align: 2,
            memory_index: 0,
        };
        let mut f = Module::default().func("scan", vec![Val::I32; 4], vec![Val::I32]);
        f.locals = vec![Val::I32; 3];
        let mut ops = vec![
            I::LocalGet(3),
            I::If(Empty),
            I::LocalGet(1),
            I::LocalGet(2),
            I::I32Store(word),
            I::End,
            I::Block(Empty),
            I::Loop(Empty),
            I::LocalGet(4),
            I::LocalGet(0),
            I::I32LtU,
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(4),
            I::LocalSet(5),
            I::LocalGet(4),
            I::I32Const(1),
            I::I32Add,
            I::LocalSet(4),
            I::LocalGet(5),
            I::LocalGet(1),
            I::I32Load(word),
            I::I32GeU,
            I::If(Empty),
            I::Unreachable,
            I::End,
        ];
        if store {
            ops.extend([I::I32Const(0), I::LocalGet(5), I::I32Store(word)]);
        }
        ops.extend([
            I::LocalGet(6),
            I::LocalGet(5),
            I::I32Add,
            I::LocalSet(6),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(6),
        ]);
        f.body = ops.into_iter().map(Ins::Op).collect();
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    #[test]
    fn a_loaded_length_is_versioned_and_its_guard_never_traps() {
        let base = loaded(false);
        let mut head = base.clone();
        assert!(run(&mut head));
        // A zero-trip loop and a first-trip load past memory: the guard
        // must not trap where the loop would not, and must trap nowhere
        // the loop would not reach.
        node(
            base,
            head,
            r"
const cases = [
 [0,64,0,1], [5,64,5,1], [5,64,6,1], [6,64,5,1], [0,64,0,0], [3,64,0,0],
 [0,-16,0,0], [0,-8,0,0], [0,65530,0,0], [1,-16,0,0], [1,65530,0,0], [1,65528,0,0]
];",
        );
        // A store in the body can change the length word.
        let mut f = loaded(true);
        f.origins = None;
        assert!(!run(&mut f));
    }

    /// `loaded(false)` with its limit loaded from the length word just
    /// before the loop, as hd's `for x in &xs` does; `between` runs
    /// between that load and the loop.
    fn loaded_limit(between: &[I]) -> Func {
        let word = wasm_encoder::MemArg {
            offset: 4,
            align: 2,
            memory_index: 0,
        };
        let mut f = loaded(false);
        let block = f
            .body
            .iter()
            .position(|i| matches!(i, Ins::Op(I::Block(_))))
            .expect("loop block");
        let mut preheader = vec![I::LocalGet(1), I::I32Load(word), I::LocalSet(0)];
        preheader.extend_from_slice(between);
        f.body
            .splice(block..block, preheader.into_iter().map(Ins::Op));
        f.origins = Some(vec![Some(7); f.body.len()]);
        f
    }

    #[test]
    fn a_limit_loaded_from_the_length_word_drops_the_check_without_a_version() {
        let base = loaded_limit(&[]);
        let mut head = base.clone();
        let (changed, loops) = hd_wasm::work::count_loop_versions(|| run(&mut head));
        assert!(changed);
        assert_eq!(loops, 0, "the header proves the check: one copy");
        assert!(
            !head
                .body
                .iter()
                .any(|i| matches!(i, Ins::Op(I::Unreachable))),
            "the check is gone"
        );
        node(
            base,
            head,
            r"
const cases = [
 [0,64,0,1], [9,64,5,1], [0,64,0,0], [0,-16,0,0], [0,65530,0,0], [0,65528,0,0]
];",
        );
        // A store between the load and the loop can change the word: the
        // loop is versioned on the loaded length instead.
        let word = wasm_encoder::MemArg {
            offset: 4,
            align: 2,
            memory_index: 0,
        };
        let mut f = loaded_limit(&[I::LocalGet(1), I::I32Const(1), I::I32Store(word)]);
        let (_, loops) = hd_wasm::work::count_loop_versions(|| run(&mut f));
        assert_eq!(loops, 1);
    }

    #[test]
    fn non_affine_negative_and_overflowing_indices_keep_their_checks() {
        // `i * i`: the product of two counter values.
        let mut square = counted(1, 0);
        let at = square
            .body
            .windows(3)
            .position(|w| {
                matches!(
                    w,
                    [
                        Ins::Op(I::I32Const(1)),
                        Ins::Op(I::LocalGet(3)),
                        Ins::Op(I::I32Mul)
                    ]
                )
            })
            .expect("scale");
        square.body[at] = Ins::Op(I::LocalGet(3));
        // `i - 1` wraps at the first trip; a scale of 2^30 can overflow the guard.
        for mut f in [square, counted(1, -1), counted(1 << 30, 0)] {
            f.origins = None;
            assert!(!run(&mut f));
        }
        // A length the loop writes.
        let mut f = counted(1, 0);
        let end = f
            .body
            .iter()
            .rposition(|x| matches!(x, Ins::Op(I::Br(0))))
            .expect("backedge");
        f.body
            .splice(end..end, [Ins::Op(I::I32Const(0)), Ins::Op(I::LocalSet(1))]);
        f.origins = None;
        assert!(!run(&mut f));
    }

    #[test]
    fn copied_index_version_work_is_linear_at_width_1000_depth_20() {
        // Width: loops in a row, and checks in one loop. Depth: blocks
        // around the checks inside the body.
        for (loops, checks, depth) in [
            (1usize, 1usize, 0usize),
            (1000, 1, 0),
            (1, 1000, 0),
            (1, 1, 20),
            (1000, 1, 20),
            (1, 1000, 20),
        ] {
            let mut f = counted(1, 0);
            f.body.clear();
            for _ in 0..loops {
                f.body.extend(counted_region(1, 1, depth, checks));
            }
            f.results.clear();
            f.origins = Some(vec![Some(7); f.body.len()]);
            let n = f.body.len();
            let mut work = 0;
            let (versioned, versions) =
                hd_wasm::work::count_loop_versions(|| rewrite(&mut f, &mut || work += 1));
            assert!(versioned);
            assert_eq!(versions, u64::try_from(loops).expect("small"));
            assert!(work <= 8 * n, "{work} > 8*{n}");
            assert!(f.body.len() <= 3 * n, "{} > 3*{n}", f.body.len());
            assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
        }
    }

    #[test]
    fn versions_preserve_early_exits_zero_trips_and_wraparound() {
        let mut f = scan(3, false, false);
        let (versioned, loops) = hd_wasm::work::count_loop_versions(|| run(&mut f));
        assert!(versioned);
        assert_eq!(loops, 1);
        compare(scan(3, false, false));
        compare(scan(4, false, false));
    }

    #[test]
    fn peeling_keeps_one_checked_fallback_per_guarded_loop() {
        // A scan's early success exits forbid peeling. Use the
        // counted reduction with four trapping bounds checks instead.
        let mut one = counted(1, 0);
        one.body = counted_region(1, 0, 0, 4);
        one.origins = None;
        let latch = one
            .body
            .iter()
            .rposition(|op| matches!(op, Ins::Op(I::Br(0))))
            .expect("backedge");
        one.body.splice(
            latch..latch,
            [
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::I32Load(wasm_encoder::MemArg {
                    offset: 0,
                    align: 2,
                    memory_index: 0,
                })),
                Ins::Op(I::Drop),
            ],
        );
        for width in [1, 100, 1000] {
            let mut f = one.clone();
            f.results.clear();
            f.body.clear();
            for _ in 0..width {
                f.body.extend_from_slice(&one.body);
            }
            let n = f.body.len();
            f.origins = Some(vec![Some(7); n]);
            let mut work = 0;
            assert_eq!(
                version_loop_bounds(&mut f, &vec![], &mut || work += 1),
                (true, true)
            );
            assert_eq!(
                f.body
                    .iter()
                    .filter(|op| matches!(op, Ins::Op(I::Unreachable)))
                    .count(),
                4 * width
            );
            assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
            assert!(work <= 64 * n, "{work} visits for {n} instructions");
        }
    }

    #[test]
    fn versions_adjust_branches_and_branch_tables_past_the_region() {
        compare(scan(3, true, false));
        compare(scan(3, true, true));
    }

    #[test]
    fn changing_lengths_bounds_and_unproved_counter_updates_keep_checks() {
        for local in [1, 2, 0] {
            let mut f = scan(3, false, false);
            let end = f
                .body
                .iter()
                .rposition(|x| matches!(x, Ins::Op(I::Br(0))))
                .expect("backedge");
            f.body.splice(
                end..end,
                [Ins::Op(I::I32Const(0)), Ins::Op(I::LocalSet(local))],
            );
            f.origins = None;
            assert!(!run(&mut f));
        }
    }

    #[test]
    fn version_work_and_output_are_linear_at_width_1000_depth_20() {
        for (width, depth) in [(1usize, 1usize), (1000, 1), (1, 20), (1000, 20)] {
            let one = scan(3, false, false);
            let region = &one.body[2..one.body.len() - 2];
            let mut f = one.clone();
            f.results.clear();
            f.body = [I::Block(Empty), I::Loop(Empty)]
                .into_iter()
                .map(Ins::Op)
                .cycle()
                .take(2 * depth)
                .collect();
            for _ in 0..width {
                f.body.extend_from_slice(region);
            }
            f.body.extend(vec![Ins::Op(I::End); 2 * depth]);
            f.origins = Some(vec![Some(7); f.body.len()]);
            let n = f.body.len();
            let mut work = 0;
            assert!(rewrite(&mut f, &mut || work += 1));
            assert!(work <= 8 * n, "{work} > 8*{n}");
            assert!(f.body.len() <= 3 * n);
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Op(I::Loop(_))))
                    .count(),
                2 * width + depth
            );
            assert_eq!(f.origins.as_ref().map(Vec::len), Some(f.body.len()));
        }
    }

    // Parameters: index, limit, length, capacity, buffer. The growth
    // branch traps so even one incorrectly skipped growth is observable.
    fn builder(stride: i32, value: i32, read: bool, copies: usize) -> Func {
        use hd_wasm::testing::module::{HEAP, mem};
        let mut f = Module::default().func("scan", vec![Val::I32; 5], vec![Val::I32; 3]);
        let word = mem(HEAP, 0, 2);
        for _ in 0..copies {
            for op in [
                I::Block(Empty),
                I::Loop(Empty),
                I::LocalGet(0),
                I::LocalGet(1),
                I::I32GeU,
                I::BrIf(1),
                I::LocalGet(0),
                I::I32Const(1),
                I::I32Add,
                I::LocalSet(0),
                I::LocalGet(3),
                I::LocalGet(2),
                I::I32LeU,
                I::If(Empty),
                I::Unreachable,
                I::End,
                I::LocalGet(4),
                I::LocalGet(2),
                I::I32Const(stride),
                I::I32Mul,
                I::I32Add,
            ] {
                f.op(op);
            }
            if read {
                f.op(I::LocalGet(4));
                f.op(I::I32Load(word));
                f.op(I::Drop);
            }
            for op in [
                I::I32Const(value),
                I::I32Store(word),
                I::LocalGet(2),
                I::I32Const(1),
                I::I32Add,
                I::LocalSet(2),
                I::Br(0),
                I::End,
                I::End,
            ] {
                f.op(op);
            }
        }
        for op in [
            I::LocalGet(0),
            I::LocalGet(2),
            I::I32Const(1024),
            I::I32Load(word),
        ] {
            f.op(op);
        }
        f
    }

    #[test]
    fn bulk_fill_preserves_growth_wrap_and_both_inductions() {
        let base = builder(4, 0x1212_1212, false, 1);
        let mut fast = base.clone();
        assert!(hd_wasm::testing::opt::guarded_fill(&mut fast, &mut || {}));
        assert!(
            fast.body
                .iter()
                .any(|i| matches!(i, Ins::Op(I::MemoryFill(_))))
        );
        node(
            base,
            fast,
            r"
const cases = [
 [3,3,0,0,-1], [4,1,1,1,-1], [2,5,1,4,1020], [2,5,1,3,1020],
 [0,2,0,2,-4], [0,2,-2,-1,1032], [0,1,1,2,-4], [-3,-1,0,2,1024]
];",
        );
    }

    #[test]
    fn bulk_fill_requires_a_contiguous_write_only_splat() {
        for mut f in [
            builder(4, 1, false, 1),
            builder(8, 0, false, 1),
            builder(4, 0, true, 1),
        ] {
            assert!(!hd_wasm::testing::opt::guarded_fill(&mut f, &mut || {}));
        }
    }

    #[test]
    fn bulk_fill_indexes_growth_arms_once() {
        for n in [100, 1000] {
            let mut f = builder(4, -1, false, n);
            let len = f.body.len();
            let mut visits = 0;
            assert!(hd_wasm::testing::opt::guarded_fill(&mut f, &mut || {
                visits += 1;
            }));
            assert_eq!(visits, 2 * len);
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Op(I::MemoryFill(_))))
                    .count(),
                n
            );
            assert!(f.body.len() < 3 * len);
        }
    }

    fn checked_loop(prefix: &[I], tail: &[I], copies: usize) -> Func {
        use hd_wasm::testing::module::{HEAP, mem};
        let mut f = Module::default().func("scan", vec![Val::I32; 4], vec![Val::I32]);
        let guard = [
            I::LocalGet(2),
            I::LocalGet(3),
            I::I32GeU,
            I::If(Empty),
            I::Unreachable,
            I::End,
        ];
        for _ in 0..copies {
            for op in [
                I::Block(Empty),
                I::Loop(Empty),
                I::LocalGet(0),
                I::LocalGet(1),
                I::I32GeU,
                I::BrIf(1),
                I::LocalGet(0),
                I::I32Const(1),
                I::I32Add,
                I::LocalSet(0),
            ]
            .into_iter()
            .chain(prefix.iter().copied())
            .chain(guard)
            .chain([
                I::I32Const(1024),
                I::LocalGet(0),
                I::I32Store(mem(HEAP, 0, 2)),
            ])
            .chain(guard)
            .chain(tail.iter().copied())
            .chain([I::Br(0), I::End, I::End])
            {
                f.op(op);
            }
        }
        f.op(I::LocalGet(0));
        f
    }

    #[test]
    fn rotate_only_checks_the_first_entered_trip() {
        // The old unconditional backedge also discarded the spare operand.
        let mut base = checked_loop(&[], &[I::I32Const(9)], 1);
        base.origins = Some(vec![Some(1); base.body.len()]);
        let mut fast = base.clone();
        assert!(hd_wasm::testing::opt::rotate_guard(&mut fast, &mut || {}));
        assert_eq!(fast.origins.as_ref().map(Vec::len), Some(fast.body.len()));
        assert_eq!(
            fast.body
                .iter()
                .filter(|i| matches!(i, Ins::Op(I::Unreachable)))
                .count(),
            1
        );
        node(
            base,
            fast,
            r"
const cases = [[4,4,9,1],[5,3,1,0],[3,4,0,1],[3,4,1,1],[0,6,2,1],[0,6,2,3],[-4,-1,0,1]];
",
        );
    }

    #[test]
    fn rotate_keeps_prior_effects_changing_operands_and_continues() {
        use hd_wasm::testing::module::{HEAP, mem};
        for mut f in [
            checked_loop(
                &[
                    I::I32Const(1024),
                    I::LocalGet(0),
                    I::I32Store(mem(HEAP, 0, 2)),
                ],
                &[],
                1,
            ),
            checked_loop(&[I::LocalGet(0), I::LocalSet(2)], &[], 1),
            checked_loop(&[], &[I::LocalGet(1), I::LocalSet(3)], 1),
            checked_loop(&[], &[I::LocalGet(0), I::BrIf(0)], 1),
            checked_loop(
                &[],
                &[I::Block(Empty), I::LocalGet(0), I::BrIf(1), I::End],
                1,
            ),
        ] {
            assert!(!hd_wasm::testing::opt::rotate_guard(&mut f, &mut || {}));
        }
    }

    #[test]
    fn rotate_visits_disjoint_loops_linearly() {
        for n in [100, 1000] {
            let mut f = checked_loop(&[], &[], n);
            let size = f.body.len();
            let mut visits = 0;
            assert!(hd_wasm::testing::opt::rotate_guard(&mut f, &mut || {
                visits += 1;
            }));
            assert!(visits <= 5 * size);
            assert_eq!(
                f.body
                    .iter()
                    .filter(|i| matches!(i, Ins::Op(I::I32LtU)))
                    .count(),
                n
            );
        }
    }
}

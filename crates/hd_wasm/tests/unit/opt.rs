mod constant;
mod live_set;

mod origin_tests {
    use hd_wasm::testing::opt::live_set::Sets;
    use hd_wasm::testing::opt::*;

    use hd_wasm::testing::module::{Count, Func, Ins, Of, Site, Sym, Symbols};
    use hd_wasm::testing::op::{LabelListId, Op as I};

    use hd_wasm::testing::module::{HEAP, Val, mem};
    use hd_wasm::testing::rt::Helper;
    use wasm_encoder::BlockType;

    #[test]
    fn else_does_not_add_a_label_to_branch_table_depths() {
        use wasm_encoder::BlockType::Empty;
        let ops = [
            I::Block(Empty),
            I::Loop(Empty),
            I::If(Empty),
            I::Else,
            I::BrTable(LabelListId(0), 3),
            I::End,
            I::End,
            I::End,
        ];
        let edges = zero_edges(&ops.map(Ins::Op), &[vec![0, 1, 2]]).unwrap();
        assert!(matches!(edges[2], ZeroEdges::Either(3, 4)));
        assert!(matches!(edges[3], ZeroEdges::Jump(6)));
        assert!(matches!(&edges[4],ZeroEdges::Table(t) if t==&[6,2,8,8]));
    }

    fn call(symbols: &Symbols, symbol: Sym) -> Ins {
        Ins::Call(symbols.intern(symbol), Site::default())
    }

    /// A count of one address by `to`: std's retain, or a count helper.
    fn count(symbols: &Symbols, to: Sym) -> Ins {
        let (retain, of) = match to {
            Sym::Inst(_) => (true, Of::Address),
            Sym::Helper(Helper::RetainKnown) => (true, Of::Known),
            Sym::Helper(Helper::ReleaseKnown) => (false, Of::Known),
            _ => (false, Of::Address),
        };
        let to = symbols.intern(to);
        Ins::Count(
            Count {
                to,
                width: 1,
                retain,
                of,
            },
            Site::default(),
        )
    }

    fn tracked(symbols: &Symbols, params: usize, locals: usize, body: Vec<Ins>) -> Func {
        let mut f = hd_wasm::testing::module::Module::default().func(
            "origins",
            vec![Val::I32; params],
            vec![],
        );
        f.symbols = symbols.clone();
        f.locals = vec![Val::I32; locals];
        f.origins = Some(
            (0..body.len())
                .map(|i| Some(10 + u32::try_from(i).unwrap()))
                .collect(),
        );
        f.body = body;
        f
    }

    fn run(mut f: Func, pass: impl Fn(&mut Func)) -> Func {
        let mut plain = f.clone();
        plain.origins = None;
        pass(&mut plain);
        pass(&mut f);
        assert_eq!(format!("{:?}", f.body), format!("{:?}", plain.body));
        assert_eq!(f.origins.as_ref().unwrap().len(), f.body.len());
        f
    }

    fn spans(f: &Func) -> Vec<u32> {
        f.origins
            .as_ref()
            .unwrap()
            .iter()
            .map(|s| s.expect("retained source"))
            .collect()
    }

    #[test]
    fn anchors_add_no_instruction_nodes_at_width_1000() {
        for width in [100, 1000] {
            let module = hd_wasm::testing::module::Module::default();
            let mut f = module.func("width", vec![], vec![]);
            for at in 0..width {
                f.at = Some(at);
                f.helper(Helper::ReleaseKnown);
            }
            assert_eq!(f.body.len(), width as usize);
            assert!(f.body.iter().enumerate().all(|(at, ins)| {
                ins.call_anchor().and_then(|a| usize::try_from(a).ok()) == Some(at)
            }));
        }
    }

    #[test]
    fn coalesce_rows_match_persistent_ranges() {
        let symbols = Symbols::default();
        for width in [63_u32, 64, 65, 129, 257] {
            // The short arm pays for only some of the long arm's holes.
            let mut body = vec![Ins::Op(I::Loop(BlockType::Empty))];
            for l in 1..width - 1 {
                body.extend([Ins::Op(I::I32Const(1)), Ins::Op(I::LocalSet(l))]);
            }
            body.extend([
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::LocalSet(width - 1)),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::If(BlockType::Empty)),
                Ins::Op(I::LocalGet(1)),
                Ins::Op(I::Drop),
                Ins::Op(I::Else),
            ]);
            for l in 2..width {
                body.extend([Ins::Op(I::LocalGet(l)), Ins::Op(I::Drop)]);
            }
            body.extend([
                Ins::Op(I::End),
                Ins::Op(I::LocalGet(0)),
                Ins::Op(I::BrIf(0)),
                Ins::Op(I::End),
            ]);
            let len = body.len();
            let mut dense = tracked(&symbols, 1, width as usize - 1, body);
            let mut sparse = dense.clone();
            // Unused locals force the same body past the row budget.
            sparse.locals.resize(64 * len, Val::I32);
            let before = live_set::hash_probes();
            let ((), work) = hd_wasm::work::count_liveness(|| coalesce(&mut dense));
            assert_eq!(live_set::hash_probes(), before);
            assert!(work <= 64 * len as u64, "{width} locals: {work} steps");
            coalesce(&mut sparse);
            assert!(live_set::hash_probes() > before);
            assert_eq!(format!("{:?}", dense.body), format!("{:?}", sparse.body));
            assert_eq!(dense.origins, sparse.origins);
        }
    }

    /// `n` values written and read inside `d` nested loops, each loop's
    /// counter read at its header and written at its end, as the lowered
    /// `for` loops are, with a suspension (a `return`) after each write.
    fn nested_loops(symbols: &Symbols, n: u32, d: u32) -> Func {
        let op = Ins::Op;
        let mut body = vec![
            op(I::LocalGet(0)),
            op(I::If(BlockType::Empty)),
            op(I::I32Const(0)),
            op(I::Drop),
            op(I::End),
        ];
        for c in 0..d {
            body.extend([
                op(I::Loop(BlockType::Empty)),
                op(I::LocalGet(1 + c)),
                op(I::Drop),
            ]);
        }
        let values = 1 + d;
        for v in 0..n {
            body.extend([op(I::I32Const(1)), op(I::LocalSet(values + v))]);
            body.extend([
                op(I::LocalGet(0)),
                op(I::If(BlockType::Empty)),
                op(I::Return),
                op(I::End),
            ]);
        }
        body.extend((0..n).flat_map(|v| [op(I::LocalGet(values + v)), op(I::Drop)]));
        for c in (0..d).rev() {
            body.extend([
                op(I::LocalGet(1 + c)),
                op(I::I32Const(1)),
                op(I::I32Add),
                op(I::LocalTee(1 + c)),
                op(I::BrIf(0)),
                op(I::End),
            ]);
        }
        tracked(symbols, 1, (1 + d + n) as usize, body)
    }

    /// The locals a run from `at` (`before`), or from just after it along
    /// each of its edges, reads before it writes, by a search per local
    /// over the instructions: the definition [`live_after`] and [`Live`]
    /// are checked against, with edges found here, not from the passes'
    /// own CFG.
    fn live_by_search(f: &Func, at: usize, before: bool) -> Vec<u32> {
        let body = &f.body;
        let (mut opens, mut ends, mut elses) =
            (Vec::new(), vec![0; body.len()], vec![None; body.len()]);
        let mut labels_at = Vec::with_capacity(body.len());
        for (i, ins) in body.iter().enumerate() {
            labels_at.push(opens.clone());
            match ins {
                Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => opens.push(i),
                Ins::Op(I::Else) => elses[*opens.last().unwrap()] = Some(i),
                Ins::Op(I::End) => {
                    if let Some(open) = opens.pop() {
                        ends[open] = i;
                    }
                }
                _ => {}
            }
        }
        let succs = |i: usize| -> Vec<usize> {
            let labels = &labels_at[i];
            let target = |d: u32| match labels.len().checked_sub(d as usize + 1) {
                None => body.len(),
                Some(k) if matches!(body[labels[k]], Ins::Op(I::Loop(_))) => labels[k] + 1,
                Some(k) => ends[labels[k]] + 1,
            };
            match &body[i] {
                Ins::Op(I::If(_)) => vec![i + 1, elses[i].unwrap_or(ends[i]) + 1],
                Ins::Op(I::Else) => vec![ends[*labels.last().unwrap()] + 1],
                Ins::Op(I::Br(d)) => vec![target(*d)],
                Ins::Op(I::BrIf(d)) => vec![i + 1, target(*d)],
                Ins::Op(I::BrTable(t, d)) => f
                    .label_list(*t)
                    .iter()
                    .chain([d])
                    .map(|d| target(*d))
                    .collect(),
                Ins::Op(I::Return | I::Unreachable) => vec![],
                _ => vec![i + 1],
            }
        };
        let n = u32::try_from(f.params.len() + f.locals.len()).unwrap();
        (0..n)
            .filter(|&l| {
                let mut seen = vec![false; body.len()];
                let mut stack = if before { vec![at] } else { succs(at) };
                while let Some(i) = stack.pop() {
                    if i >= body.len() || std::mem::replace(&mut seen[i], true) {
                        continue;
                    }
                    match body[i] {
                        Ins::Op(I::LocalGet(x)) if x == l => return true,
                        Ins::Op(I::LocalSet(x) | I::LocalTee(x)) if x == l => {}
                        _ => stack.extend(succs(i)),
                    }
                }
                false
            })
            .collect()
    }

    fn assert_live_after_everywhere(f: &Func) {
        for at in 0..f.body.len() {
            assert_eq!(
                live_after(f, at),
                Some(live_by_search(f, at, false)),
                "after {at} of {:?}",
                f.body
            );
        }
    }

    /// #2401's and #2453's shapes, the query asked after every
    /// instruction and every block's sets checked, inside
    /// loops too: nested loops with a suspension (a `return`) inside the
    /// innermost; a `br` out of several levels; a `br_if` from an inner
    /// loop back to an outer header; a `block` inside a `loop`.
    #[test]
    fn live_after_answers_the_shapes_of_nested_loops() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let (get, set, tee) = (
            |l| op(I::LocalGet(l)),
            |l| op(I::LocalSet(l)),
            |l| op(I::LocalTee(l)),
        );
        let (lp, bl, end) = (
            op(I::Loop(BlockType::Empty)),
            op(I::Block(BlockType::Empty)),
            op(I::End),
        );
        let (drop, one) = (op(I::Drop), op(I::I32Const(1)));
        let bodies = [
            // A resume entry, then three loops, the innermost suspending
            // between a value's write and its read.
            vec![
                get(0),
                op(I::If(BlockType::Empty)),
                one,
                set(1),
                op(I::Else),
                one,
                set(2),
                end,
                lp,
                get(1),
                drop,
                lp,
                lp,
                get(2),
                set(3),
                get(0),
                op(I::If(BlockType::Empty)),
                op(I::Return),
                end,
                get(3),
                drop,
                get(4),
                op(I::BrIf(0)),
                end,
                get(5),
                op(I::BrIf(0)),
                end,
                one,
                set(5),
                get(1),
                tee(1),
                op(I::BrIf(0)),
                end,
            ],
            // A `br` out of three levels, past a read after the loop.
            vec![
                bl,
                bl,
                lp,
                get(0),
                op(I::BrIf(2)),
                get(1),
                set(2),
                get(3),
                op(I::BrIf(0)),
                end,
                get(2),
                drop,
                end,
                get(4),
                drop,
                end,
                get(1),
                drop,
            ],
            // A `br_if` from the inner loop back to the outer header,
            // which reads what the inner loop wrote.
            vec![
                lp,
                get(2),
                drop,
                lp,
                one,
                set(2),
                get(0),
                op(I::BrIf(1)),
                get(3),
                set(4),
                get(1),
                op(I::BrIf(0)),
                end,
                get(4),
                drop,
                end,
            ],
            // A `block` inside a `loop`: a write the branch skips.
            vec![
                lp,
                bl,
                get(0),
                op(I::BrIf(0)),
                one,
                set(1),
                end,
                get(1),
                drop,
                one,
                set(1),
                get(2),
                op(I::BrIf(0)),
                end,
            ],
            // A `br_table` to a loop header and out of it.
            vec![
                bl,
                lp,
                get(1),
                drop,
                get(0),
                op(I::BrTable(LabelListId(0), 1)),
                end,
                end,
                get(2),
                drop,
            ],
            // A tail after a loop's last backedge, inside its `loop` but
            // outside its natural loop, writing what the header reads.
            vec![
                lp,
                get(1),
                drop,
                get(0),
                op(I::BrIf(0)),
                one,
                set(1),
                end,
                get(1),
                drop,
            ],
            // A `br` from an inner loop to the outer loop's tail, which
            // writes what the outer header reads; the inner loop writes
            // what the tail reads, and only on some runs.
            vec![
                lp,
                get(3),
                drop,
                bl,
                lp,
                get(0),
                op(I::BrIf(1)),
                get(0),
                op(I::If(BlockType::Empty)),
                one,
                set(4),
                end,
                get(1),
                op(I::BrIf(0)),
                end,
                end,
                get(4),
                drop,
                one,
                set(3),
                get(2),
                op(I::BrIf(0)),
                end,
            ],
        ];
        for body in bodies {
            let mut f = tracked(&symbols, 1, 5, body);
            f.labels = vec![vec![0, 1]];
            assert_live_after_everywhere(&f);
        }
    }

    /// [`live_after`] and [`Live`] against the search on structured
    /// bodies drawn at random: loops, blocks and ifs nested to depth
    /// six, reads and writes of six locals, and `br_if`, `br` and
    /// `br_table` to every enclosing label, out of several loops at once.
    #[test]
    fn live_after_matches_a_search_on_random_bodies() {
        let symbols = Symbols::default();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            u32::try_from(seed % u64::from(n)).unwrap()
        };
        for _ in 0..600 {
            let mut body = Vec::new();
            let mut labels = Vec::new();
            let mut depth = 0u32;
            for _ in 0..48 {
                let l = next(6);
                match next(13) {
                    0 | 1 if depth < 6 => {
                        body.push(Ins::Op(I::Loop(BlockType::Empty)));
                        depth += 1;
                    }
                    2 if depth < 6 => {
                        body.push(Ins::Op(I::Block(BlockType::Empty)));
                        depth += 1;
                    }
                    3 if depth < 6 => {
                        body.extend([Ins::Op(I::LocalGet(l)), Ins::Op(I::If(BlockType::Empty))]);
                        depth += 1;
                    }
                    4 if depth > 0 => {
                        body.push(Ins::Op(I::End));
                        depth -= 1;
                    }
                    5 | 6 => {
                        body.extend([Ins::Op(I::LocalGet(l)), Ins::Op(I::BrIf(next(depth + 1)))]);
                    }
                    7 => body.push(Ins::Op(I::Br(next(depth + 1)))),
                    8 => {
                        let list = (0..=next(3)).map(|_| next(depth + 1)).collect();
                        labels.push(list);
                        body.extend([
                            Ins::Op(I::LocalGet(l)),
                            Ins::Op(I::BrTable(
                                LabelListId(u32::try_from(labels.len() - 1).unwrap()),
                                next(depth + 1),
                            )),
                        ]);
                    }
                    9 | 10 => body.extend([Ins::Op(I::I32Const(1)), Ins::Op(I::LocalSet(l))]),
                    _ => body.extend([Ins::Op(I::LocalGet(l)), Ins::Op(I::Drop)]),
                }
            }
            body.extend((0..depth).map(|_| Ins::Op(I::End)));
            let mut f = tracked(&symbols, 1, 5, body);
            f.labels = labels;
            assert_live_after_everywhere(&f);
        }
    }

    /// #2401: the query's work is linear in width and depth together:
    /// the full fixed point walked the inner body once more per level.
    #[test]
    fn live_after_work_has_no_loop_depth_factor() {
        let symbols = Symbols::default();
        let work = |n: u32, d: u32| {
            let f = nested_loops(&symbols, n, d);
            let (live, work) = hd_wasm::work::count_liveness(|| live_after(&f, 2));
            // Every counter is read before written; no value is.
            assert_eq!(live, Some((0..=d).collect::<Vec<_>>()));
            work
        };
        let shallow = work(1000, 2);
        for d in [5, 10, 20] {
            let deep = work(1000, d);
            assert!(
                deep <= shallow + shallow / 10,
                "depth {d}: {deep} against {shallow}"
            );
        }
    }

    #[test]
    fn liveness_revisits_only_the_blocks_a_backedge_reaches() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        // A long run of forward blocks, then a loop that reads local 1
        // before it writes it, so the read reaches the loop's head again
        // over the backedge.
        for prefix in [16usize, 256, 1024] {
            let mut body = Vec::new();
            for _ in 0..prefix {
                body.extend([
                    op(I::Block(BlockType::Empty)),
                    op(I::LocalGet(0)),
                    op(I::BrIf(0)),
                    op(I::End),
                ]);
            }
            body.extend([
                op(I::Loop(BlockType::Empty)),
                op(I::LocalGet(1)),
                op(I::Drop),
                op(I::LocalGet(0)),
                op(I::LocalSet(1)),
                op(I::LocalGet(0)),
                op(I::BrIf(0)),
                op(I::End),
            ]);
            let f = tracked(&symbols, 1, 1, body);
            let mut live = Live::blocks(&f, None, Sets::default()).expect("blocks");
            assert!(!live.forward);
            let blocks = live.starts.len();
            let mut visits = 0;
            live.settle_with(&f, || visits += 1);
            // The backedge sends only the loop's blocks and the one
            // before it round again, not every block once more.
            assert!(visits <= blocks + 4, "{visits} visits of {blocks} blocks");
            // Local 1 is live into every block before the loop: its
            // first read is of the zero it starts with.
            assert!(
                live.into[..blocks - 2]
                    .iter()
                    .all(|&row| live.sets.contains(row, 1))
            );
            assert!(live.sets.contains(live.into[0], 0));
        }
    }

    /// A copy shares its source's local only where no other value of the
    /// copy reaches: a branch around the copy brings the copy's older
    /// value to the join, so the two stay apart. Without the branch they
    /// share and the copy goes.
    #[test]
    fn a_copy_joined_by_a_branch_around_it_keeps_its_own_local() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let release = count(&symbols, Sym::Helper(Helper::ReleaseRef));
        for branch in [true, false] {
            let mut body = vec![
                op(I::I32Const(7)),
                op(I::LocalSet(1)),
                op(I::I32Const(1)),
                op(I::LocalSet(2)),
                op(I::Block(BlockType::Empty)),
            ];
            if branch {
                body.extend([op(I::LocalGet(0)), op(I::BrIf(0))]);
            }
            body.extend([
                op(I::LocalGet(1)),
                op(I::LocalSet(2)),
                op(I::End),
                op(I::LocalGet(2)),
                release,
                op(I::LocalGet(1)),
                release,
            ]);
            let f = run(tracked(&symbols, 1, 2, body), coalesce);
            assert_eq!(f.locals.len(), if branch { 2 } else { 1 }, "{:?}", f.body);
        }
    }

    #[test]
    fn coalescing_removes_self_copies_without_renaming_a_local() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let uses = vec![
            op(I::LocalGet(0)),
            op(I::Drop),
            op(I::LocalGet(1)),
            op(I::Drop),
            op(I::LocalGet(2)),
            op(I::Drop),
        ];
        for prefix in [
            vec![op(I::LocalGet(1)), op(I::LocalSet(1))],
            vec![
                op(I::LocalGet(0)),
                op(I::LocalGet(1)),
                op(I::LocalSet(1)),
                op(I::LocalSet(0)),
            ],
            vec![op(I::LocalGet(1)), op(I::LocalTee(1)), op(I::LocalSet(1))],
            vec![
                op(I::LocalGet(1)),
                op(I::LocalTee(1)),
                op(I::LocalTee(1)),
                op(I::LocalSet(1)),
            ],
        ] {
            let n = prefix.len();
            let mut body = prefix;
            body.extend(uses.clone());
            let f = run(tracked(&symbols, 3, 0, body), coalesce);
            assert_eq!(format!("{:?}", f.body), format!("{uses:?}"));
            assert_eq!(
                spans(&f),
                (n..n + uses.len())
                    .map(|i| 10 + u32::try_from(i).unwrap())
                    .collect::<Vec<_>>()
            );
            assert_eq!(f.params.len(), 3);
        }
    }

    #[test]
    fn self_copy_cleanup_preserves_other_bundle_writes_and_clobbers() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let uses = vec![
            op(I::LocalGet(0)),
            op(I::Drop),
            op(I::LocalGet(1)),
            op(I::Drop),
            op(I::LocalGet(2)),
            op(I::Drop),
        ];
        for (prefix, kept) in [
            (
                vec![
                    op(I::LocalGet(0)),
                    op(I::LocalGet(1)),
                    op(I::LocalSet(2)),
                    op(I::LocalSet(0)),
                ],
                vec![1, 2],
            ),
            (
                vec![
                    op(I::LocalGet(0)),
                    op(I::LocalGet(1)),
                    op(I::LocalSet(1)),
                    op(I::LocalTee(0)),
                    op(I::Drop),
                ],
                vec![0, 4],
            ),
            (
                vec![
                    op(I::LocalGet(0)),
                    op(I::LocalGet(1)),
                    op(I::LocalSet(0)),
                    op(I::LocalSet(1)),
                ],
                vec![0, 1, 2, 3],
            ),
            (
                vec![
                    op(I::LocalGet(0)),
                    op(I::LocalGet(1)),
                    op(I::LocalSet(0)),
                    op(I::LocalSet(0)),
                ],
                vec![0, 1, 2, 3],
            ),
        ] {
            let n = prefix.len();
            let mut expected: Vec<_> = kept.iter().map(|&i| prefix[i]).collect();
            expected.extend(uses.clone());
            let origins: Vec<_> = kept
                .into_iter()
                .chain(n..n + uses.len())
                .map(|i| 10 + u32::try_from(i).unwrap())
                .collect();
            let mut body = prefix;
            body.extend(uses.clone());
            let f = run(tracked(&symbols, 3, 0, body), coalesce);
            assert_eq!(format!("{:?}", f.body), format!("{expected:?}"));
            assert_eq!(spans(&f), origins);
        }
    }

    /// Each set of a multi-value copy pairs with its get from the end of
    /// the run of gets, a tee ends the run, and a set whose source an
    /// earlier set of the run wrote copies nothing.
    #[test]
    fn copy_sources_pair_each_set_of_a_run_with_its_get() {
        let op = Ins::Op;
        let body = [
            op(I::LocalGet(1)),
            op(I::LocalGet(2)),
            op(I::LocalSet(1)),
            op(I::LocalSet(2)),
            op(I::LocalGet(3)),
            op(I::LocalTee(4)),
            op(I::I32Const(0)),
            op(I::LocalSet(5)),
            op(I::LocalGet(4)),
            op(I::LocalGet(3)),
            op(I::LocalSet(6)),
            op(I::LocalTee(7)),
        ];
        assert_eq!(
            copy_sources(&body, 8),
            [
                None,
                None,
                Some((2, 1)),
                None,
                None,
                Some((3, 4)),
                None,
                None,
                None,
                None,
                Some((3, 9)),
                Some((4, 8)),
            ]
        );
    }

    #[test]
    fn coalescing_keeps_apart_locals_live_over_a_backedge_or_from_entry() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let release = count(&symbols, Sym::Helper(Helper::ReleaseRef));
        let locals = |f: &Func| f.locals.len();
        // Local 1 is read in the loop before local 2 is written there, but
        // the backedge reads 1 again: they never share.
        let looped = vec![
            op(I::I32Const(5)),
            op(I::LocalSet(1)),
            op(I::Loop(BlockType::Empty)),
            op(I::LocalGet(1)),
            release,
            op(I::I32Const(7)),
            op(I::LocalSet(2)),
            op(I::LocalGet(2)),
            release,
            op(I::LocalGet(0)),
            op(I::BrIf(0)),
            op(I::End),
        ];
        assert_eq!(locals(&run(tracked(&symbols, 1, 2, looped), coalesce)), 2);
        // Local 2 is written in one arm only, so the read after the `if`
        // may read its zero: it is live from the entry, and does not take
        // local 1's, whose value is dead by then.
        let one_arm = vec![
            op(I::I32Const(9)),
            op(I::LocalSet(1)),
            op(I::LocalGet(1)),
            release,
            op(I::LocalGet(0)),
            op(I::If(BlockType::Empty)),
            op(I::I32Const(3)),
            op(I::LocalSet(2)),
            op(I::End),
            op(I::LocalGet(2)),
            release,
        ];
        assert_eq!(locals(&run(tracked(&symbols, 1, 2, one_arm), coalesce)), 2);
        // With both arms writing it, local 2 is not live at entry and
        // shares a local with 1 or the parameter, both dead by then.
        let both_arms = vec![
            op(I::I32Const(9)),
            op(I::LocalSet(1)),
            op(I::LocalGet(1)),
            release,
            op(I::LocalGet(0)),
            op(I::If(BlockType::Empty)),
            op(I::I32Const(3)),
            op(I::LocalSet(2)),
            op(I::Else),
            op(I::I32Const(4)),
            op(I::LocalSet(2)),
            op(I::End),
            op(I::LocalGet(2)),
            release,
        ];
        assert_eq!(
            locals(&run(tracked(&symbols, 1, 2, both_arms), coalesce)),
            1
        );
        // A copy of a running total whose source is written again only
        // after the copy's last read shares the total's local, and the
        // copy goes, in and out of a loop.
        for looping in [false, true] {
            let mut body = vec![op(I::I32Const(1)), op(I::LocalSet(1))];
            if looping {
                body.push(op(I::Loop(BlockType::Empty)));
            }
            body.extend([
                op(I::LocalGet(1)),
                op(I::LocalSet(2)),
                op(I::LocalGet(0)),
                release,
                op(I::LocalGet(2)),
                op(I::I32Const(1)),
                op(I::I32Add),
                op(I::LocalSet(1)),
            ]);
            if looping {
                body.extend([op(I::LocalGet(0)), op(I::BrIf(0)), op(I::End)]);
            }
            body.extend([op(I::LocalGet(1)), release]);
            let f = run(tracked(&symbols, 1, 2, body), coalesce);
            assert_eq!(locals(&f), 1, "{looping}: {:?}", f.body);
            let copies = f.body.windows(2).filter(
                |w| matches!(w, [Ins::Op(I::LocalGet(a)), Ins::Op(I::LocalSet(b))] if a == b),
            );
            assert_eq!(copies.count(), 0, "{:?}", f.body);
        }
        // A copy whose source is written while the copy is still live
        // keeps a local of its own (the parameter, read last, keeps its).
        let clobbered = vec![
            op(I::I32Const(1)),
            op(I::LocalSet(1)),
            op(I::LocalGet(1)),
            op(I::LocalSet(2)),
            op(I::I32Const(2)),
            op(I::LocalSet(1)),
            op(I::LocalGet(2)),
            op(I::LocalGet(1)),
            op(I::I32Add),
            release,
            op(I::LocalGet(0)),
            release,
        ];
        assert_eq!(
            locals(&run(tracked(&symbols, 1, 2, clobbered), coalesce)),
            2
        );
    }

    #[test]
    fn coalesced_locals_never_hold_two_live_values() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let release = count(&symbols, Sym::Helper(Helper::ReleaseRef));
        // Locals 1 and 2 live one after the other: one local. Local 3
        // overlaps local 4, and local 5 is read before any write, so it
        // keeps its own zero while 4 is live.
        let body = vec![
            op(I::LocalGet(0)),
            op(I::LocalSet(1)),
            op(I::LocalGet(1)),
            release,
            op(I::LocalGet(0)),
            op(I::I32Eqz),
            op(I::LocalSet(2)),
            op(I::LocalGet(2)),
            release,
            op(I::I32Const(7)),
            op(I::LocalSet(3)),
            op(I::I32Const(8)),
            op(I::LocalSet(4)),
            op(I::LocalGet(3)),
            op(I::LocalGet(4)),
            op(I::I32Add),
            release,
            op(I::LocalGet(5)),
            release,
        ];
        let mut f = run(tracked(&symbols, 1, 5, body), coalesce);
        let named: Vec<u32> = f
            .body
            .iter()
            .filter_map(|i| match i {
                Ins::Op(I::LocalGet(l) | I::LocalSet(l)) => Some(*l),
                _ => None,
            })
            .collect();
        // 1 and 2 take the parameter's local, whose value is dead after
        // its last read; 3 joins them too. 4 and 5 stay apart.
        assert_eq!(named, [0, 0, 0, 0, 0, 1, 0, 1, 2], "{:?}", f.body);
        assert_eq!(f.locals.len(), 2);
        // A copy whose source keeps its value shares the source's local
        // and goes.
        f = run(
            tracked(
                &symbols,
                1,
                1,
                vec![
                    op(I::LocalGet(0)),
                    op(I::LocalSet(1)),
                    op(I::LocalGet(0)),
                    release,
                    op(I::LocalGet(1)),
                    release,
                ],
            ),
            coalesce,
        );
        assert_eq!(f.body.len(), 4);
        assert!(f.locals.is_empty());
        // A two-value copy shares each source's local and goes, though
        // first fit would put its first destination in the parameter's
        // class.
        f = run(
            tracked(
                &symbols,
                1,
                4,
                vec![
                    op(I::LocalGet(0)),
                    op(I::I32Eqz),
                    op(I::LocalSet(1)),
                    op(I::LocalGet(0)),
                    op(I::I32Eqz),
                    op(I::LocalSet(2)),
                    op(I::LocalGet(1)),
                    op(I::LocalGet(2)),
                    op(I::LocalSet(4)),
                    op(I::LocalSet(3)),
                    op(I::LocalGet(3)),
                    release,
                    op(I::LocalGet(4)),
                    release,
                ],
            ),
            coalesce,
        );
        assert_eq!(f.body.len(), 10, "{:?}", f.body);
    }

    #[test]
    fn an_if_with_nothing_in_it_drops_its_test() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let empty = wasm_encoder::BlockType::Empty;
        // A pure test goes; a call's stays and its result
        // is dropped; an `if` with something in it stays.
        let f = run(
            tracked(
                &symbols,
                1,
                0,
                vec![
                    op(I::LocalGet(0)),
                    op(I::I32Load(mem(HEAP, 8, 2))),
                    op(I::I32Eqz),
                    op(I::If(empty)),
                    op(I::End),
                    call(&symbols, Sym::Helper(Helper::Alloc)),
                    op(I::If(empty)),
                    op(I::End),
                    op(I::LocalGet(0)),
                    op(I::If(empty)),
                    op(I::Unreachable),
                    op(I::End),
                ],
            ),
            |f| {
                drops(f);
            },
        );
        assert_eq!(
            format!("{:?}", f.body),
            format!(
                "{:?}",
                [
                    call(&symbols, Sym::Helper(Helper::Alloc)),
                    op(I::Drop),
                    op(I::LocalGet(0)),
                    op(I::If(empty)),
                    op(I::Unreachable),
                    op(I::End),
                ]
            )
        );
    }

    #[test]
    fn a_drop_takes_back_what_pushed_its_value() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        // A discarded field read; a tee that is dropped;
        // an addition of a read and a constant; a call's result stays.
        let f = run(
            tracked(
                &symbols,
                1,
                1,
                vec![
                    op(I::LocalGet(0)),
                    op(I::I32Load(mem(HEAP, 8, 2))),
                    op(I::Drop),
                    op(I::I32Const(3)),
                    op(I::LocalTee(1)),
                    op(I::Drop),
                    op(I::LocalGet(0)),
                    op(I::I32Load(mem(HEAP, 0, 2))),
                    op(I::I32Const(4)),
                    op(I::I32Add),
                    op(I::Drop),
                    call(&symbols, Sym::Helper(Helper::Alloc)),
                    op(I::Drop),
                ],
            ),
            |f| {
                drops(f);
            },
        );
        assert_eq!(
            format!("{:?}", f.body),
            format!(
                "{:?}",
                [
                    op(I::I32Const(3)),
                    op(I::LocalSet(1)),
                    call(&symbols, Sym::Helper(Helper::Alloc)),
                    op(I::Drop),
                ]
            )
        );
        assert_eq!(spans(&f), [13, 15, 21, 22]);
        // A division can trap, so it stays and its result is dropped.
        let f = run(
            tracked(
                &symbols,
                1,
                0,
                vec![
                    op(I::LocalGet(0)),
                    op(I::I32Const(2)),
                    op(I::I32DivS),
                    op(I::Drop),
                ],
            ),
            |f| {
                drops(f);
            },
        );
        assert_eq!(f.body.len(), 4);
    }

    /// A dropped `select` of three reads leaves no code: it takes three
    /// operands and has no other effect.
    #[test]
    fn drops_take_back_a_discarded_select_and_its_operands() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let mut f = tracked(
            &symbols,
            2,
            0,
            vec![
                op(I::LocalGet(0)),
                op(I::LocalGet(1)),
                op(I::LocalGet(0)),
                op(I::Select),
                op(I::Drop),
            ],
        );
        assert!(drops(&mut f));
        assert!(f.body.is_empty(), "{:?}", f.body);
    }

    #[test]
    fn drops_narrow_a_wide_product_and_remove_both_discarded_results() {
        let symbols = Symbols::default();
        let op = Ins::Op;
        let mut f = tracked(
            &symbols,
            2,
            0,
            vec![
                op(I::LocalGet(0)),
                op(I::LocalGet(1)),
                op(I::I64MulWideU),
                op(I::Drop),
            ],
        );
        assert!(drops(&mut f));
        assert_eq!(
            format!("{:?}", f.body),
            format!(
                "{:?}",
                [op(I::LocalGet(0)), op(I::LocalGet(1)), op(I::I64Mul)]
            )
        );
        assert!(!drops(&mut f));

        let mut f = tracked(
            &symbols,
            2,
            0,
            vec![
                op(I::LocalGet(0)),
                op(I::LocalGet(1)),
                op(I::I64MulWideU),
                op(I::Drop),
                op(I::Drop),
            ],
        );
        assert!(drops(&mut f));
        assert!(f.body.is_empty());
    }
}

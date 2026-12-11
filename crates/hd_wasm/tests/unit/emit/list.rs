use hd_base::HashMap;
use hd_tir::ir::Ref;
use hd_wasm::testing::emit::list::constant_origin;

mod loop_guards {
    use hd_base::{DefId, NodeIdx};
    use hd_tir::ir::{Body, BodyKind, NONE, Phase, Ref, Tag, Topology};
    use hd_tir::own::EntryTest;
    use hd_types::Ty;
    use hd_wasm::testing::emit::list::empty_loop_exit;

    fn inst(b: &mut Body, tag: Tag, a: u32, w: u32, ty: Ty) -> u32 {
        let i = u32::try_from(b.len()).unwrap_or(NONE);
        assert_ne!(i, NONE, "generated body fits the TIR index space");
        b.tags.push(tag);
        b.data.push([a, w]);
        b.ty.push(ty);
        b.syn.push(NodeIdx::NONE);
        i
    }

    fn block(b: &mut Body, items: &[u32]) -> u32 {
        let list = b.push_record(items);
        inst(b, Tag::Block, list, NONE, Ty::VOID)
    }

    fn body() -> Body {
        let mut b = Body::new(DefId::NONE, BodyKind::Fn);
        b.phase = Phase::Lowered;
        b.consts.push((Ty::BOOL, 1));
        b
    }

    fn add_loop(b: &mut Body, inner: Option<u32>, leaves_on_true: bool) -> (u32, EntryTest, u32) {
        let label = u32::try_from(b.label_inst.len()).unwrap_or(NONE);
        assert_ne!(label, NONE, "generated labels fit the TIR index space");
        b.label_inst.push(NONE);
        let jump = inst(b, Tag::Break, label, NONE, Ty::NEVER);
        let exit = block(b, &[jump]);
        let items = inner.map_or_else(Vec::new, |l| vec![b.data[l as usize][0], l]);
        let iteration = block(b, &items);
        let arms = if leaves_on_true {
            [exit, iteration]
        } else {
            [iteration, exit]
        };
        let arms = b.push_record(&arms);
        let test = inst(b, Tag::If, Ref::konst(0).0, arms, Ty::VOID);
        let statements = block(b, &[exit, iteration, test]);
        let l = inst(b, Tag::Loop, statements, NONE, Ty::VOID);
        b.label_inst[label as usize] = l;
        (
            l,
            EntryTest {
                test,
                iteration,
                leaves_on_true,
                prefix: 0,
            },
            exit,
        )
    }

    #[test]
    fn only_an_unlabelled_single_valueless_break_can_skip_the_first_test() {
        for leaves_on_true in [false, true] {
            let mut b = body();
            let (l, e, exit) = add_loop(&mut b, None, leaves_on_true);
            let topo = Topology::new(&b);
            assert_eq!(hd_tir::own::entry_test(&b, &topo, l), Some(e));
            assert_eq!(empty_loop_exit(&b, &topo, l, e), Some(exit));
            let list = b.data[exit as usize][0];
            let jump = b.record(list)[0];

            b.data[jump as usize][1] = Ref::konst(0).0;
            assert_eq!(empty_loop_exit(&b, &topo, l, e), None);
            b.data[jump as usize][1] = NONE;
            b.data[exit as usize][1] = jump;
            assert_eq!(empty_loop_exit(&b, &topo, l, e), None);
            b.data[exit as usize][1] = NONE;
            b.ty[l as usize] = Ty::BOOL;
            assert_eq!(empty_loop_exit(&b, &topo, l, e), None);
            b.ty[l as usize] = Ty::VOID;

            let wrapper = block(&mut b, &[jump]);
            b.data[exit as usize][0] = b.push_record(&[wrapper]);
            assert_eq!(empty_loop_exit(&b, &Topology::new(&b), l, e), None);
            // A raw prefix is never filtered away, even an empty child block.
            let work = block(&mut b, &[]);
            b.data[exit as usize][0] = b.push_record(&[work, jump]);
            assert_eq!(empty_loop_exit(&b, &Topology::new(&b), l, e), None);
            b.data[exit as usize][0] = list;

            b.label_inst.push(exit);
            assert_eq!(empty_loop_exit(&b, &Topology::new(&b), l, e), None);
            b.label_inst.pop();
            b.label_inst[0] = exit;
            assert_eq!(empty_loop_exit(&b, &Topology::new(&b), l, e), None);
        }
    }

    #[test]
    fn guard_exit_queries_count_once_at_width_1000_and_depth_20() {
        for width in [100, 1000] {
            let mut b = body();
            let mut queries = Vec::new();
            let mut roots = Vec::new();
            for _ in 0..width {
                let mut inner = None;
                for depth in 0..20 {
                    let (l, e, exit) = add_loop(&mut b, inner, depth % 2 == 0);
                    queries.push((l, e, exit));
                    inner = Some(l);
                }
                if let Some(l) = inner {
                    roots.extend([b.data[l as usize][0], l]);
                }
            }
            let root = block(&mut b, &roots);
            b.sub_root.push(root);
            let topo = Topology::new(&b);
            let ((), work) = hd_wasm::work::count_control(|| {
                for (l, e, exit) in queries {
                    assert_eq!(empty_loop_exit(&b, &topo, l, e), Some(exit));
                }
            });
            assert_eq!(work, width * 20);
        }
    }
}

#[test]
fn shared_wrapper_origins_visit_each_node_once_including_misses() {
    for (width, depth) in [(100_u32, 20), (1000, 20), (20, 1000)] {
        for succeeds in [true, false] {
            let mut origins = HashMap::default();
            let mut work = 0;
            // A shared chain and a distinct wrapper for each literal item.
            // Every operand precedes its user, as verified TIR requires.
            let parent = |i, work: &mut usize| {
                *work += 1;
                if i == 0 {
                    succeeds.then_some(Ref::CONST_BIT)
                } else if i < depth {
                    Some(i - 1)
                } else {
                    Some(depth - 1)
                }
            };
            let expected = succeeds.then_some(Ref::CONST_BIT);
            for item in depth..depth + width {
                assert_eq!(
                    constant_origin(&mut origins, item, |i| parent(i, &mut work)),
                    expected,
                );
            }
            assert_eq!(work, (width + depth) as usize);
            assert_eq!(origins.len(), work);
            for _ in 0..10 {
                for item in depth..depth + width {
                    assert_eq!(
                        constant_origin(&mut origins, item, |i| parent(i, &mut work)),
                        expected,
                    );
                }
            }
            assert_eq!(work, (width + depth) as usize);
        }
    }
}

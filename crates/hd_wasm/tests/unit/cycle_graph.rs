mod tests {
    use hd_base::DefId;
    use hd_types::{AdtId, InternPool, ParamRef, Ty, TyData};
    use hd_wasm::testing::cycle_graph::*;

    fn shape(parts: Vec<Ty>) -> Shape {
        Shape {
            parts,
            value_open: false,
            object_open: false,
            endless: false,
        }
    }
    #[test]
    fn structural_rank_work_is_linear_and_cached_across_overlapping_roots() {
        for (width, depth) in [(1000, 20), (1, 1000), (1, 10000)] {
            let pool = InternPool::default();
            let mut root = Ty::I32;
            let mut roots = Vec::new();
            for _ in 0..depth {
                root = pool.product(pool.list(&vec![root; width]), None);
                roots.push(root);
            }
            let mut ranks = Ranks::default();
            assert_eq!(ranks.get(&pool, root), u32::try_from(depth).unwrap());
            assert!(ranks.visits <= 4 * (depth * (width + 1) + 1));
            let before = ranks.visits;
            for root in roots {
                ranks.get(&pool, root);
            }
            assert_eq!(
                ranks.visits - before,
                depth,
                "cached queries do not walk accumulated types"
            );
        }
    }

    #[test]
    fn components_distinguish_a_cycle_from_a_parent_that_only_reaches_it() {
        let mut graph = Graph::default();
        let classify = |ty: Ty| match ty.0 {
            1 => shape(vec![Ty(2), Ty(3)]),
            2 => shape(vec![Ty(2)]),
            _ => Shape {
                value_open: true,
                object_open: true,
                ..shape(vec![])
            },
        };
        let root = graph.get(Ty(1), classify);
        assert!(root.value && !root.recursive);
        let cycle = graph.get(Ty(2), classify);
        assert!(cycle.recursive && !cycle.value);
    }
    #[test]
    fn deep_and_wide_queries_share_linear_work_in_both_query_orders() {
        for (width, depth) in [(1000u32, 20u32), (1, 1000), (1, 10000)] {
            let count = width * depth;
            let classify = |ty: Ty| {
                let parts = if ty.0 == count + 1 {
                    (0..width).map(|i| Ty((i + 1) * depth)).collect()
                } else if ty.0 % depth == 1 {
                    vec![]
                } else {
                    vec![Ty(ty.0 - 1)]
                };
                shape(parts)
            };
            for reverse in [false, true] {
                let mut graph = Graph::default();
                let order: Vec<_> = if reverse {
                    (1..=count + 1).rev().collect()
                } else {
                    (1..=count + 1).collect()
                };
                for n in order {
                    let facts = graph.get(Ty(n), classify);
                    assert!(!facts.value && !facts.recursive);
                }
                assert!(
                    graph.visits <= 12 * (count + width + 1) as usize,
                    "{} visits for width {width}, depth {depth}",
                    graph.visits
                );
            }
        }
    }
    #[test]
    fn every_three_node_graph_matches_transitive_closure_in_both_query_orders() {
        for edges in 0..512u32 {
            let adjacent = |a: usize, b: usize| edges & (1 << (3 * a + b)) != 0;
            let mut reach = [[false; 3]; 3];
            for (a, row) in reach.iter_mut().enumerate() {
                for (b, edge) in row.iter_mut().enumerate() {
                    *edge = adjacent(a, b);
                }
            }
            for via in 0..3 {
                for a in 0..3 {
                    for b in 0..3 {
                        reach[a][b] |= reach[a][via] && reach[via][b];
                    }
                }
            }
            for terminals in 0..8u32 {
                let capable = |a: usize| {
                    terminals & (1 << a) != 0
                        || (0..3).any(|b| reach[a][b] && terminals & (1 << b) != 0)
                };
                for order in [[0, 1, 2], [2, 1, 0]] {
                    let mut graph = Graph::default();
                    for a in order {
                        let result = graph.get(Ty(a), |ty| Shape {
                            parts: (0..3)
                                .filter(|&b| adjacent(ty.0 as usize, b))
                                .map(|b| Ty(u32::try_from(b).unwrap()))
                                .collect(),
                            value_open: terminals & (1 << ty.0) != 0,
                            object_open: false,
                            endless: false,
                        });
                        assert_eq!(
                            result.value,
                            capable(a as usize),
                            "edges {edges}, terminals {terminals}, node {a}"
                        );
                        assert_eq!(
                            result.object,
                            (0..3).any(|b| adjacent(a as usize, b) && capable(b))
                        );
                        assert_eq!(result.recursive, reach[a as usize][a as usize]);
                    }
                }
            }
        }
    }

    #[test]
    fn growing_families_stop_and_remain_conservative() {
        let mut graph = Graph::default();
        let result = graph.get(Ty(1), |ty| Shape {
            endless: ty.0 == 2,
            ..shape(vec![Ty(ty.0 + 1)])
        });
        assert!(result.value && result.object && result.recursive);
        assert!(graph.visits <= 24);
    }

    /// `declared[k]` gives the members of declaration `k + 1`, which has
    /// one parameter.
    fn growing(pool: &InternPool, declared: &[Vec<Ty>]) -> Vec<bool> {
        let members = |def: DefId| declared[def.raw() as usize - 1].clone();
        let mut growth = Growth::default();
        (1..=u32::try_from(declared.len()).unwrap())
            .rev()
            .map(|k| growth.grows(pool, DefId::from_raw(k), &members))
            .rev()
            .collect()
    }

    #[test]
    fn a_declaration_grows_only_on_a_cycle_that_wraps_its_parameter() {
        let pool = InternPool::default();
        let param = |k| {
            pool.intern_ty(&TyData::Param(ParamRef {
                owner: DefId::from_raw(k),
                index: 0,
            }))
        };
        let of = |k, t| {
            pool.intern_ty(&TyData::Adt(
                AdtId::Declared(DefId::from_raw(k)),
                pool.list(&[t]),
            ))
        };
        let pair = |t| pool.product(pool.list(&[t, t]), None);
        // 1 holds itself at a pair of its parameter, and 2 holds 1. 3 and
        // 4 hold each other, and only 4 wraps. 5 holds itself unchanged,
        // under a fixed argument, and wrapped in what forgets it. 6 holds
        // its parameter, as an optional does.
        let declared = [
            vec![param(1), of(6, of(1, pair(param(1))))],
            vec![of(1, param(2))],
            vec![of(4, param(3))],
            vec![of(6, of(3, of(6, param(4))))],
            vec![of(5, param(5)), of(5, Ty::I32), of(6, of(6, param(5)))],
            vec![param(6)],
        ];
        assert_eq!(
            growing(&pool, &declared),
            [true, false, true, true, false, false]
        );
    }

    #[test]
    fn growth_reads_each_declaration_once() {
        let pool = InternPool::default();
        let n = 5000u32;
        let param = |k| {
            pool.intern_ty(&TyData::Param(ParamRef {
                owner: DefId::from_raw(k),
                index: 0,
            }))
        };
        // A chain of declarations, each holding the next at a pair.
        let reads = std::cell::Cell::new(0);
        let members = |def: DefId| {
            reads.set(reads.get() + 1);
            if def.raw() == n {
                return Vec::new();
            }
            let t = param(def.raw());
            let arg = pool.product(pool.list(&[t, t]), None);
            vec![pool.intern_ty(&TyData::Adt(
                AdtId::Declared(DefId::from_raw(def.raw() + 1)),
                pool.list(&[arg]),
            ))]
        };
        let mut growth = Growth::default();
        for k in 1..=n {
            assert!(!growth.grows(&pool, DefId::from_raw(k), &members));
        }
        assert_eq!(reads.get(), n);
    }
}

//! Algebra and structural-sharing costs of visible-unit contexts.
use std::collections::BTreeSet;

use hd_driver::{testing::UnitSet, work::count_context_work};
use hd_testkit::programs::{Holds, module_chain};

fn set(values: impl IntoIterator<Item = u32>) -> UnitSet {
    values
        .into_iter()
        .fold(UnitSet::default(), |s, v| s.union(&UnitSet::singleton(v)))
}

#[test]
fn shared_unit_sets_merge_dense_sparse_and_overlapping_dependencies() {
    let mut seed = 17u32;
    let mut sets = Vec::new();
    for n in 0..40 {
        let mut expected = BTreeSet::new();
        for i in 0..n * 7 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            expected.insert(if n % 2 == 0 { seed } else { i });
        }
        expected.extend([0, 63, 64, 127, u32::MAX, 1 << 31]);
        sets.push((set(expected.iter().copied()), expected));
    }
    for (a, ae) in &sets {
        let reversed = set(ae.iter().rev().copied());
        assert_eq!(
            a.iter().collect::<Vec<_>>(),
            reversed.iter().collect::<Vec<_>>()
        );
        assert_ne!(
            a.iter().collect::<Vec<_>>(),
            UnitSet::default().iter().collect::<Vec<_>>()
        );
        for (b, be) in &sets {
            let expected: Vec<_> = ae.union(be).copied().collect();
            assert_eq!(a.union(b).iter().collect::<Vec<_>>(), expected);
            assert_eq!(b.union(a).iter().collect::<Vec<_>>(), expected);
        }
        assert_eq!(
            a.iter().collect::<Vec<_>>(),
            ae.iter().copied().collect::<Vec<_>>()
        );
    }
}

#[test]
fn extending_contexts_costs_the_added_units_not_copied_closures() {
    let measure = |width: u32, depth: u32| {
        let ((), work) = count_context_work(|| {
            let mut previous = UnitSet::default();
            let mut retained = Vec::new();
            for level in 0..depth {
                let mut next = previous.clone();
                for item in 0..width {
                    next = next.union(&UnitSet::singleton(level * width + item));
                }
                retained.push(next.clone());
                previous = next;
            }
            // Rejoining an identical ancestor must be a pointer hit, not
            // a walk of its members. Retained contexts remain immutable.
            for s in &retained {
                let _ = s.union(s);
            }
        });
        work
    };
    // Unit keys still occupy at most32 bits of the common128-bit trie.
    let path_bound = 2 * u64::from(u32::BITS + 1);
    for depth in [1, 20] {
        for width in [100, 1000] {
            let work = measure(width, depth);
            assert!(
                work.tree > 0
                    && work.tree <= path_bound * u64::from(width * depth) + u64::from(depth),
                "{work:?}"
            );
            assert_eq!(work.items, 0);
        }
    }
}

#[test]
fn dependency_context_folds_are_linear_at_width_1000_and_depth_20() {
    use hd_base::UnitId;
    use hd_project::ModuleGraph;
    let measure = |width: u32, depth: u32| {
        let mut graph = ModuleGraph::default();
        let mut previous = None;
        let mut next = 0u32;
        for _ in 0..depth {
            let start = next;
            for _ in 0..width {
                let id = UnitId::from_raw(next);
                next += 1;
                graph.uses.push(previous.into_iter().collect());
                graph.order.push(id);
            }
            let id = UnitId::from_raw(next);
            next += 1;
            graph
                .uses
                .push((start..start + width).map(UnitId::from_raw).collect());
            graph.order.push(id);
            previous = Some(id);
        }
        let (contexts, work) = count_context_work(|| hd_driver::testing::unit_contexts(&graph));
        assert_eq!(
            contexts.last().map(|s| s.iter().count()),
            Some(graph.uses.len())
        );
        // Counts above exclude this one intentional inspection. Building
        // contexts must never enumerate the dependencies' unit members.
        assert_eq!(work.items, 0);
        let edges = graph.uses.iter().map(Vec::len).sum::<usize>();
        assert!(
            work.graph <= 2 * (graph.uses.len() + edges) as u64,
            "{work:?}"
        );
        work
    };
    let path_bound = 2 * u64::from(u32::BITS - 6 + 1);
    for depth in [1, 20] {
        for width in [100, 1000] {
            let work = measure(width, depth);
            // One insertion and at most two dependency edges per node;
            // each shared-parent union follows at most the u32 key path.
            let vertices = (width + 1) * depth;
            assert!(
                work.tree <= path_bound * u64::from(3 * vertices),
                "{work:?}"
            );
        }
    }
}

fn measured_reader_work(count: usize, holds: Holds) -> hd_driver::work::ContextWork {
    use hd_driver::{Goal, build};

    let sources = module_chain(count, holds);
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let (out, work) = count_context_work(|| build(&host, "app", &Goal::Analyze));
    assert!(!out.diags.has_errors(), "{}", out.render());
    work
}

#[test]
fn context_work_with_argument_owned_impls_shares_candidate_directories() {
    let [zero, small, large] =
        [0, 100, 1000].map(|n| measured_reader_work(n, Holds::AnImplementation).items);
    let (a, b) = (small - zero, large - zero);
    assert!(a > 0 && b <= 12 * a, "reader members {a} -> {b}");
}

#[test]
fn context_work_reader_members_grow_linearly() {
    let [zero, small, large] = [0, 100, 1000].map(|n| measured_reader_work(n, Holds::Nothing));
    let (small_graph, large_graph) = (small.graph - zero.graph, large.graph - zero.graph);
    assert!(
        small_graph > 0 && large_graph <= 12 * small_graph,
        "{small:?} -> {large:?}"
    );
    let (small_items, large_items) = (small.items - zero.items, large.items - zero.items);
    assert!(
        small_items > 0 && large_items <= 12 * small_items,
        "reader members: {small:?} -> {large:?}"
    );
}

#[test]
fn shared_contexts_preserve_each_units_exact_reach_in_reverse_query_order() {
    use hd_base::UnitId;
    use hd_project::ModuleGraph;
    // Logical DAG order deliberately differs from unit-ID order. Querying
    // dependents first exercises lazy folding, joins and cached ancestors.
    for round in 0..8u32 {
        let count = 64u32;
        let id = |rank| (rank * 17 + round) % count;
        let mut graph = ModuleGraph {
            uses: vec![Vec::new(); count as usize],
            ..ModuleGraph::default()
        };
        let mut seed = round + 1;
        for rank in 0..count {
            for prior in 0..rank {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if seed % 7 == 0 {
                    graph.uses[id(rank) as usize].push(UnitId::from_raw(id(prior)));
                }
            }
        }
        graph.order = (0..count).rev().map(|r| UnitId::from_raw(id(r))).collect();
        let actual = hd_driver::testing::unit_contexts(&graph);
        for (start, context) in graph.order.iter().zip(actual) {
            let mut expected = BTreeSet::new();
            let mut pending = vec![*start];
            while let Some(unit) = pending.pop() {
                if expected.insert(unit.raw()) {
                    pending.extend_from_slice(&graph.uses[unit.idx()]);
                }
            }
            assert_eq!(
                context.iter().collect::<Vec<_>>(),
                expected.into_iter().collect::<Vec<_>>()
            );
        }
    }
}

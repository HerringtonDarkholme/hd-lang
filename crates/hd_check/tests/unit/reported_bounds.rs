use hd_check::testing::Reported;
use std::{cell::Cell, hash::Hash};

#[test]
fn predicate_membership_and_trial_rollback_do_linear_work() {
    #[derive(Clone, Copy)]
    struct Key<'a>(usize, &'a Cell<usize>);
    impl PartialEq for Key<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.1.set(self.1.get() + 1);
            self.0 == other.0
        }
    }
    impl Eq for Key<'_> {}
    impl Hash for Key<'_> {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            self.1.set(self.1.get() + 1);
            self.0.hash(state);
        }
    }
    let [before, pending, key, mark, state, old_target, target] =
        hd_check::testing::reported_bound_storage_sizes();
    println!(
        "reported bounds storage: pending {before}->{pending}, key+undo {key}+{key}, checkpoint {mark}, per-body {state}, target {old_target}->{target}"
    );
    for width in [256, 1024] {
        let work = Cell::new(0);
        let mut reported = Reported::default();
        for n in 0..width {
            reported.insert(Key(n, &work));
        }
        let mark = reported.mark();
        for n in 0..width {
            reported.insert(Key(n, &work));
            reported.insert(Key(n + width, &work));
        }
        reported.rollback(mark);
        assert_eq!(reported.mark(), width);
        for n in 0..width {
            assert!(reported.contains(&Key(n, &work)));
            assert!(!reported.contains(&Key(n + width, &work)));
        }
        assert!(
            work.get() < 30 * width,
            "{} operations for {width}",
            work.get()
        );
    }
}

#[test]
fn error_keys_never_walk_wide_open_or_already_closed_roots() {
    hd_check::testing::with_checker(|checker| {
        let pool = checker.pool();
        for width in [256, 1024] {
            let vars: Vec<_> = (0..width)
                .map(|_| checker.infer().fresh(pool, hd_types::VarKind::General))
                .collect();
            let root = pool.product(pool.list(&vars), None);
            let ((), work) = hd_types::work::count_type_nodes(|| {
                for _ in 0..width {
                    assert!(
                        hd_check::testing::closed_report_root(checker.infer(), pool, root)
                            .is_none()
                    );
                }
            });
            assert_eq!(work, 0, "open diagnostic root: width {width}");
            // Keep the first key lookup cold: it must not discover a result.
            // The resolver counts compound nodes, not inference-variable leaves.
            let (_, discovering_work) =
                hd_types::work::count_type_nodes(|| checker.infer().resolve(pool, root));
            assert!(discovering_work > 0);
            for variable in vars {
                checker
                    .infer()
                    .unify(pool, variable, hd_types::Ty::I32)
                    .unwrap();
            }
            // Normal type checking may resolve it; key formation may only use
            // that existing closed answer, never do its own discovery walk.
            let closed = checker.infer().resolve(pool, root);
            let ((), work) = hd_types::work::count_type_nodes(|| {
                for _ in 0..width {
                    assert_eq!(
                        hd_check::testing::closed_report_root(checker.infer(), pool, root),
                        Some(closed)
                    );
                }
            });
            assert_eq!(work, 0, "cached closed diagnostic root: width {width}");
        }
    });
}

#[test]
fn deferred_closed_failures_recheck_once_at_width_and_depth() {
    for width in [100, 1_000] {
        let (queries, remaining) = hd_check::testing::deferred_bound_work(width, 20);
        assert_eq!(
            queries, width as u64,
            "one ordinary solve per deferred failure"
        );
        assert_eq!(
            remaining, 0,
            "a failed prerequisite never enters a retry pass"
        );
    }
}

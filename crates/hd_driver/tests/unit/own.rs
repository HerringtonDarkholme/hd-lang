use hd_base::DefId;
use hd_driver::testing::{RefFacts, TypeFacts, TypeTable, read_only_factories, ref_facts};
use hd_tir::ir::Callee;
use hd_types::{Ty, TyData, TyList};

mod owned_cache_tests {
    use hd_base::{BuildProfile, Hash128};
    use hd_cache::{CacheStore, EntryKind, MemoryStore};
    use hd_intern::{PathTable, ShardedInterner};
    use hd_types::InternPool;

    use crate::support::build_on;
    use hd_driver::testing::verify_stored_bodies;
    use hd_driver::{CacheVerification, Packages};

    /// Programs over much of std: JSON and serde, maps, sorting, strings,
    /// closures, tasks and trait values.
    const PROGRAMS: [&str; 5] = [
        include_str!("../../../../bench/programs/json/main.hd"),
        include_str!("../../../../bench/programs/integer-map-count/main.hd"),
        include_str!("../../../../bench/programs/task-pipeline/main.hd"),
        include_str!("../../../../bench/programs/string-builder/main.hd"),
        include_str!("../../../../bench/programs/plugins/main.hd"),
    ];

    /// Serially and on a pool of four: a build counts what its passes do
    /// on any thread, so no count depends on which thread runs a pass.
    const JOBS: [Option<usize>; 2] = [None, Some(4)];

    fn build(
        store: &MemoryStore,
        text: &str,
        profile: BuildProfile,
        jobs: Option<usize>,
    ) -> hd_driver::Output {
        verified_build(store, text, profile, jobs, false)
    }

    /// A dev build; with `verify`, one that verifies the ownership passes'
    /// output in any compiler (`Packages::verify_own`), as a compiler with
    /// debug assertions verifies every build's.
    fn verified_build(
        store: &MemoryStore,
        text: &str,
        profile: BuildProfile,
        jobs: Option<usize>,
        verify: bool,
    ) -> hd_driver::Output {
        let packages = Packages {
            build_profile: profile,
            level: hd_base::OptLevel::Dev,
            verify_own: verify,
            ..Packages::default()
        };
        build_on(store, text, &packages, jobs)
    }

    #[test]
    fn cache_auditing_shares_keys_and_preserves_fresh_verification() {
        let program = |label: &str| {
            include_str!("programs/owned-cache/cache-audit-policy.hd").replace("__LABEL__", label)
        };
        for checked in [false, true] {
            let store = MemoryStore::default();
            let make = |cache_verification| Packages {
                verify_own: true,
                cache_verification,
                checked,
                ..Packages::default()
            };
            let first = build_on(
                &store,
                &program("first"),
                &make(CacheVerification::Always),
                None,
            );
            assert!(first.counters.elaborated_verified > 0);
            // A changed root forces collection/linking again. Its std
            // instances retain their keys when the audit policy changes.
            let trusted = build_on(
                &store,
                &program("second"),
                &make(CacheVerification::TrustValidated),
                None,
            );
            assert!(trusted.counters.hit("owned") > 0);
            assert!(trusted.counters.units_reused > 0);
            assert_eq!(
                trusted.counters.elaborated_verified,
                trusted.counters.miss("owned") + trusted.counters.uncached_owned
            );
            if checked {
                assert_eq!(
                    trusted.counters.stored_verified,
                    trusted.counters.hit("owned")
                );
            } else {
                assert_eq!(trusted.counters.stored_verified, 0);
            }
            let reference = build_on(
                &MemoryStore::default(),
                &program("second"),
                &make(CacheVerification::Always),
                None,
            );
            assert_eq!(trusted.wasm, reference.wasm, "checked={checked}");
            let audited = build_on(
                &store,
                &program("third"),
                &make(CacheVerification::Always),
                None,
            );
            assert!(audited.counters.hit("owned") > 0);
            assert_eq!(
                audited.counters.stored_verified,
                audited.counters.hit("owned")
            );
            assert_eq!(
                audited.counters.elaborated_verified,
                audited.counters.miss("owned") + audited.counters.uncached_owned
            );
        }
    }

    /// Every std body these programs own is verified in its elaborated
    /// form by the build that makes it and stored once per profile, its
    /// wire form decodes into another run's tables and encodes back to the
    /// same bytes, and a later build takes each from the store, whose
    /// owned verifier accepts it.
    #[test]
    fn every_std_body_owned_form_round_trips() {
        verify_stored_bodies();
        for jobs in JOBS {
            let store = MemoryStore::default();
            let mut made = 0;
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                let (mut owned, mut verified) = (0, 0);
                for text in PROGRAMS {
                    let out = verified_build(&store, text, profile, jobs, true);
                    owned += out.counters.miss("owned") + out.counters.uncached_owned;
                    verified += out.counters.elaborated_verified;
                }
                // Each cached or supplied body a cold build owns, once,
                // after its last lowering. Supplied glue and exclusive
                // copies have no separate Owned cache lookup.
                assert_eq!(verified, owned, "{profile:?} at {jobs:?} jobs");
                made += owned;
            }
            assert!(made > 380, "{made} bodies owned cold at {jobs:?} jobs");
            let owned: Vec<Hash128> = store
                .drain_new()
                .into_iter()
                .filter_map(|(kind, key)| (kind == EntryKind::Owned).then_some(key))
                .collect();
            assert!(owned.len() > 380, "{} owned std bodies", owned.len());
            // A store with only the owned bodies: the builds below check,
            // collect and link again, and take every std body from it.
            let warm = MemoryStore::default();
            for key in &owned {
                let entry = store.get(EntryKind::Owned, key).expect("stored");
                let (_, sections) = hd_cache::decode_entry(&entry).expect("an entry");
                let wire = sections[1].1;
                let (pool, paths, syms) = (
                    InternPool::new(),
                    PathTable::new(),
                    ShardedInterner::default(),
                );
                // Other IDs than the writer's run.
                paths.item("zzz", "a", "b");
                let body = hd_tir::wire::read_body(wire, &pool, &paths, &syms).expect("decodes");
                let again = hd_tir::wire::write_body(&body, &pool, &paths, &syms).expect("encodes");
                assert_eq!(wire, &again[..], "{key:?}");
                warm.put(EntryKind::Owned, key, &entry);
            }
            // Verifying as the cold builds did: whether a build verifies
            // its owned forms is part of their key.
            let (mut hits, mut checked) = (0, 0);
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                for text in PROGRAMS {
                    let out = verified_build(&warm, text, profile, jobs, true);
                    assert_eq!(out.counters.misses.get("owned"), None);
                    assert_eq!(
                        out.counters.elaborated_verified, out.counters.uncached_owned,
                        "a warm build verifies only freshly supplied ownership forms"
                    );
                    hits += out.counters.hit("owned");
                    checked += out.counters.stored_verified;
                }
            }
            assert_eq!(checked, hits, "at {jobs:?} jobs");
            assert!(hits >= owned.len());
        }
    }

    /// A build verifies each body's elaborated form when it verifies the
    /// ownership passes: a checked or `verify_own` build in any compiler,
    /// and every build in one with debug assertions. Any other build
    /// verifies none, in either profile: `BuildProfile::Checked` selects
    /// checked arithmetic, not a checked build.
    #[test]
    fn only_a_verifying_build_verifies_elaborated_bodies() {
        let text = include_str!("programs/owned-cache/list-into-iter.hd");
        for jobs in JOBS {
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                for (checked, verify_own) in [(false, false), (false, true), (true, false)] {
                    let packages = Packages {
                        build_profile: profile,
                        level: hd_base::OptLevel::Dev,
                        checked,
                        verify_own,
                        ..Packages::default()
                    };
                    let out = build_on(&MemoryStore::default(), text, &packages, jobs);
                    let owned = out.counters.miss("owned") + out.counters.uncached_owned;
                    let verifies = checked || verify_own || cfg!(debug_assertions);
                    assert!(owned > 0);
                    assert_eq!(
                        out.counters.elaborated_verified,
                        if verifies { owned } else { 0 },
                        "{profile:?}, checked {checked}, verify_own {verify_own}, {jobs:?} jobs"
                    );
                }
            }
        }
    }

    /// A body that moves its parameter before every way out keeps no flag
    /// no drop reads, so a warm build that takes it from a store holding
    /// only owned entries verifies it (#2860): `List.into_iter`, and
    /// base64's decoding, which reaches it.
    #[test]
    fn a_warm_owned_cache_verifies_a_moved_parameters_body() {
        const PROGRAMS: [&str; 2] = [
            include_str!("programs/owned-cache/list-into-iter.hd"),
            include_str!("programs/owned-cache/base64-decode.hd"),
        ];
        verify_stored_bodies();
        for (text, jobs) in PROGRAMS.into_iter().flat_map(|t| JOBS.map(|j| (t, j))) {
            let store = MemoryStore::default();
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                build(&store, text, profile, jobs);
            }
            let warm = MemoryStore::default();
            for (kind, key) in store.drain_new() {
                if kind == EntryKind::Owned {
                    warm.put(kind, &key, &store.get(kind, &key).expect("stored"));
                }
            }
            let (mut hits, mut checked) = (0, 0);
            for profile in [BuildProfile::Checked, BuildProfile::Release] {
                let out = build(&warm, text, profile, jobs);
                assert_eq!(out.counters.misses.get("owned"), None);
                hits += out.counters.hit("owned");
                checked += out.counters.stored_verified;
            }
            assert!(hits > 0);
            assert_eq!(checked, hits, "at {jobs:?} jobs");
        }
    }

    /// `main` calling `wide` functions that each call `wide` others.
    fn fan_out(wide: usize, seed: i64) -> String {
        use std::fmt::Write as _;
        let mut text = String::new();
        for b in 0..wide {
            for a in 0..wide {
                let _ = write!(
                    text,
                    "fn a{b}_{a}(x: i64) -> i64:\n    let mut s = x\n    for k in 0..{}:\n        s = s * {} + k\n    return s % 1000003\n\n",
                    a + 3,
                    b + 5
                );
            }
            let calls: Vec<String> = (0..wide).map(|a| format!("a{b}_{a}(x)")).collect();
            let _ = write!(
                text,
                "fn b{b}(x: i64) -> i64:\n    return {}\n\n",
                calls.join(" + ")
            );
        }
        let calls: Vec<String> = (0..wide).map(|b| format!("b{b}({seed})")).collect();
        text + &format!(
            "pub fn main() -> void $ Console:\n    println(\"${{{}}}\")\n",
            calls.join(" + ")
        )
    }

    /// The independent leaves are all in batches, once each, even on
    /// one worker. An edit above the fan-out reuses those same bodies.
    #[test]
    fn dev_walk_batches_independent_inlining() {
        for width in [8, 32] {
            let first = fan_out(width, 1);
            let second = fan_out(width, 2);
            let mut reference = None;
            for jobs in [Some(1), Some(8)] {
                let store = MemoryStore::default();
                let cold = build(&store, &first, BuildProfile::Checked, jobs);
                let batched = cold.counters.batched_inlines;
                assert!(
                    batched >= width * width,
                    "{width} at {jobs:?} jobs: {batched}"
                );
                assert!(batched <= cold.counters.miss("owned") + cold.counters.uncached_owned);
                let warm = build(&store, &second, BuildProfile::Checked, jobs);
                assert_eq!(warm.counters.miss("owned"), 1);
                assert_eq!(warm.counters.batched_inlines, 0);
                let results = (cold.wasm, warm.wasm, batched);
                if let Some(expected) = &reference {
                    assert!(expected == &results, "worker count changed width {width}");
                }
                reference = Some(results);
            }
        }
    }

    /// After an edit of `main` alone, the callees of each body the walk
    /// takes from the store were probed when it took it: the probes a walk
    /// makes one at a time do not grow with the bodies `main` reaches.
    #[test]
    fn stored_bodies_callees_are_probed_ahead() {
        for jobs in JOBS {
            let serial = |wide| {
                let store = MemoryStore::default();
                build(&store, &fan_out(wide, 1), BuildProfile::Checked, jobs);
                let out = build(&store, &fan_out(wide, 2), BuildProfile::Checked, jobs);
                assert_eq!(
                    out.counters.misses.get("owned"),
                    Some(&1),
                    "only `main` misses"
                );
                out.counters.owned_serial_probes
            };
            assert_eq!(serial(4), serial(8), "at {jobs:?} jobs");
        }
    }
}

#[test]
fn supplied_factory_effects_preserve_external_initializers_and_target_identity()
-> Result<(), String> {
    use hd_tir::ir::{BodyKind, Providers, TirBuilder};
    let pool = hd_types::InternPool::new();
    let target = Ty::I32;
    let helper = |def: u32, callee: Option<(u32, Ty)>| {
        let mut b = TirBuilder::new(DefId::from_raw(def), BodyKind::Handle);
        let root = b.open_block();
        if let Some((called, target)) = callee {
            b.call(
                &Callee::Item {
                    def: DefId::from_raw(called),
                    targs: pool.list(&[target]),
                },
                &[],
                Providers::None,
                Ty::VOID,
                hd_base::NodeIdx::NONE,
            );
        }
        let root = b.close_block(root, None, Ty::VOID, hd_base::NodeIdx::NONE);
        b.finish(root, &[]).map_err(|errors| format!("{errors:?}"))
    };
    let index = [(DefId::from_raw(1), 0), (DefId::from_raw(2), 1)]
        .into_iter()
        .collect();
    let static_family = [helper(1, Some((2, target)))?, helper(2, None)?];
    assert!(read_only_factories(
        &pool,
        target,
        &static_family,
        &index,
        &|_| true
    ));
    let effectful = [helper(1, Some((2, target)))?, helper(2, Some((3, target)))?];
    assert!(!read_only_factories(
        &pool,
        target,
        &effectful,
        &index,
        &|_| true
    ));
    assert!(read_only_factories(
        &pool,
        target,
        &effectful,
        &index,
        &|_| false
    ));
    let other_target = [helper(1, Some((2, Ty::BOOL)))?, helper(2, None)?];
    assert!(!read_only_factories(
        &pool,
        target,
        &other_target,
        &index,
        &|_| true
    ));
    Ok(())
}

#[test]
fn a_function_beside_a_counted_reference_may_hold_a_local_reference() {
    let pool = hd_types::InternPool::new();
    let ptr = DefId::from_raw(1);
    let boxed = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        counted: true,
        mutable: false,
    });
    let callback = pool.intern_ty(&TyData::Fn {
        params: TyList::EMPTY,
        result: Ty::I32,
        row: hd_types::RowId::EMPTY,
        suspends: false,
        inputs: hd_types::Inputs::Fixed,
        deps: hd_types::FnDeps::NONE,
    });
    let pair = |right| pool.product(pool.list(&[boxed, right]), None);
    let mut memo = TypeTable::default();
    let mut only = |t| {
        let f = ref_facts(&pool, (ptr, DefId::from_raw(2)), t, &mut memo);
        f.only_counted && f.counted
    };
    assert!(only(pair(Ty::STRING)));
    assert!(!only(pair(callback)));
}

/// A suspension holds what its call's arguments held, which its type does
/// not show (`ref.dep.suspension`): `Suspend[*i32]`, and a tuple holding
/// one, may hold a suspension, and not only counted references. Their
/// `holds` stays the type's, which other passes read.
#[test]
fn a_suspension_may_hold_what_its_type_does_not_show() {
    let pool = hd_types::InternPool::new();
    let (ptr, suspend) = (DefId::from_raw(1), DefId::from_raw(2));
    let boxed = pool.intern_ty(&TyData::Ref {
        inner: Ty::I32,
        counted: true,
        mutable: false,
    });
    let declared = |def, args: &[Ty]| {
        pool.intern_ty(&TyData::Adt(
            hd_types::AdtId::Declared(def),
            pool.list(args),
        ))
    };
    let suspension = declared(suspend, &[boxed]);
    let mut memo = TypeTable::default();
    let mut facts = |t| ref_facts(&pool, (ptr, suspend), t, &mut memo);
    for t in [
        suspension,
        pool.product(pool.list(&[Ty::I32, suspension]), None),
    ] {
        let f = facts(t);
        assert!(f.suspension && f.holds && !f.only_counted, "{f:?}");
    }
    let plain = facts(declared(suspend, &[Ty::I32]));
    assert!(plain.suspension && !plain.holds, "{plain:?}");
    let other = facts(declared(DefId::from_raw(3), &[boxed]));
    assert!(!other.suspension && other.only_counted, "{other:?}");
}

#[test]
fn the_type_table_indexes_pool_types_and_maps_body_local_ones() {
    let facts = |holds| TypeFacts {
        refs: RefFacts {
            holds,
            ..RefFacts::NONE
        },
        layout: None,
        mode: None,
        function_input: None,
        collection: None,
        by_address: None,
    };
    let mut table = TypeTable::default();
    let (far, near, local) = (Ty(1_000), Ty(3), Ty(Ty::I32.0 | 0x8000_0000));
    assert!(local.is_local() && !far.is_local());
    table.insert(far, facts(true));
    table.insert(near, facts(false));
    table.insert(local, facts(true));
    assert!(table.contains(far) && table.contains(near) && table.contains(local));
    assert!(!table.contains(Ty(999)) && !table.contains(Ty(5_000)));
    assert_eq!(table.global.len(), 1_001);
    assert_eq!(table.local.len(), 1);
    // ruled out: a missing entry; both were inserted above.
    table.get_mut(near).expect("an entry").layout = Some((true, None));
    // ruled out: a missing entry; both were inserted above.
    table.get_mut(local).expect("an entry").layout = Some((false, Some(true)));
    assert_eq!(table.get(near).and_then(|f| f.layout), Some((true, None)));
    assert_eq!(
        table.get(local).and_then(|f| f.layout),
        Some((false, Some(true)))
    );
    assert!(table.get_mut(Ty(7)).is_none());
}

/// #3296: a component owned inside a recursive one, by a nested walk on
/// the same thread, hands the outer component its assumptions back, after
/// it ends and after its passes panic.
#[test]
fn a_nested_component_keeps_the_outer_components_assumptions() {
    assert!(hd_driver::testing::nested_owning_keeps_assumptions());
}

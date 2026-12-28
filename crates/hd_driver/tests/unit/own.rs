mod owned_cache_tests {
    use hd_base::{BuildProfile, Hash128};
    use hd_cache::{CacheStore, EntryKind, MemoryStore};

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
            // A checked build trusts them too (#3130, amended): its
            // fresh work is verified above, and none of its hits.
            assert_eq!(trusted.counters.stored_verified, 0, "checked={checked}");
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
                // verify_stored_bodies checks the exact wire bytes below
                // in the fresh run that knows the instance arguments.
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
}

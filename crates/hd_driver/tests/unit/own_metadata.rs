use hd_base::BuildProfile;
use hd_cache::MemoryStore;
use hd_driver::testing::{arm_metadata_checks, metadata_checks};

use crate::support::build_at;

/// Ownership guards and equivalent IR representations from real checked
/// programs (the checks live in `src/own/test_hooks.rs`). The checks see
/// the bodies the passes own, so each build has a store of its own: a
/// release build takes a component its store holds (`own/reuse.rs`).
#[test]
fn corrupt_ownership_metadata_from_a_real_program_is_rejected() {
    arm_metadata_checks();
    for source in [
        include_str!("../cases/counts/local-reference-alias-adaptations.hd"),
        include_str!("../cases/counts/returned-call-owner-handoffs.hd"),
        include_str!("../cases/own/conditional-match-uniqueness.hd"),
        include_str!("../cases/own/deferred-uniqueness-sequences.hd"),
    ] {
        build_at(
            &MemoryStore::default(),
            source,
            BuildProfile::Release,
            hd_base::OptLevel::Optimized,
        );
    }
    let (variants, corrupted) = metadata_checks();
    assert_eq!(variants, Some([1; 3]));
    let corrupted = corrupted.expect("active corruption checks");
    assert_eq!(corrupted, [1; 16]);
}

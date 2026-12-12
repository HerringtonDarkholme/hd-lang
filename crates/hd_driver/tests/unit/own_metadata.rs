use hd_base::BuildProfile;
use hd_cache::MemoryStore;
use hd_driver::Packages;
use hd_driver::testing::{arm_metadata_checks, metadata_checks};

use crate::support::build_on;

/// Ownership guards and equivalent IR representations from real checked
/// programs (the checks live in `src/own/test_hooks.rs`). The checks see
/// the bodies the passes own, so each build has a store of its own: a
/// release build takes a component its store holds (`own/reuse.rs`).
/// Serially and on a pool of four: the checks a test arms reach the
/// passes on every thread of its builds, and each runs once.
/// An irrefutable `match` inside a loop: its decision ends in an
/// unconditional arm, which the trapping-decision variant replaces.
const LOOP_MATCH: &str = "use std.meta.inline

@inline(.Never)
fn pair(i: i32) -> (i32, i32):
    (i, i * 2)

@inline(.Never)
fn score(n: i32) -> i32:
    let total = 0
    let i = 0
    while i < n:
        match pair(i):
            (a, b) => total += a + b
        i += 1
    total

pub fn main() -> void $ Console:
    println(score(10))
";

#[test]
fn corrupt_ownership_metadata_from_a_real_program_is_rejected() {
    for jobs in [None, Some(4)] {
        arm_metadata_checks();
        for source in [
            include_str!("../cases/counts/local-reference-alias-adaptations.hd"),
            include_str!("../cases/counts/returned-call-owner-handoffs.hd"),
            include_str!("../cases/own/conditional-match-uniqueness.hd"),
            include_str!("../cases/own/deferred-uniqueness-sequences.hd"),
            LOOP_MATCH,
        ] {
            let packages = Packages {
                build_profile: BuildProfile::Release,
                level: hd_base::OptLevel::Optimized,
                ..Packages::default()
            };
            build_on(&MemoryStore::default(), source, &packages, jobs);
        }
        let (variants, corrupted) = metadata_checks();
        assert_eq!(variants, Some([1; 2]), "at {jobs:?} jobs");
        let corrupted = corrupted.expect("active corruption checks");
        assert_eq!(corrupted, [1; 14], "at {jobs:?} jobs");
    }
}

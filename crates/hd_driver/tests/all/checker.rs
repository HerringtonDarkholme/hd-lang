//! M4a's exit: every `lib/std` body checks through `InferTable`, the
//! solver and `TirBuilder` to verified TIR with no diagnostic when std is
//! the root package. The checker's errors in user programs are stage cases
//! (`tests/cases/checker-programs/`, `tests/cases/checker/`).

use hd_cache::MemoryStore;
use hd_driver::{Goal, build};

/// Every module checks: each `.hd` file of `lib/std`, plus the compiler-supplied
/// `std.rt.entry`, with the trait default bodies among the bodies. The count
/// comes from `hd_testkit::std_sources`, so adding a std module needs no edit here.
#[test]
fn every_std_body_checks_with_no_diagnostic() {
    let src = hd_testkit::std_sources();
    let modules = hd_project::SourceSet::list(&src).len();
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&src, &store);
    let out = build(&host, "std", &Goal::Analyze);
    assert_eq!(out.counters.modules_checked.len(), modules);
    assert_eq!(out.diags.len(), 0, "{}", out.render());
}

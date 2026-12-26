//! What a body's pointers access and lend is in its owned form, so the store
//! keeps it with the body, and the program decides its loans from all of
//! them at each build (`selfhost/src/mono/loans.hd`). Another function's
//! edit can change what a stored body's own unit emits: whether a binding it
//! refers to is an object, and the types behind a `*dyn` it receives
//! through. A warm build's module is a cold build's after each (#3342).

use hd_cache::CacheStore;
use hd_driver::{CacheVerification, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

fn build(store: &dyn CacheStore, text: &str, verify: bool) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", text);
    let host = hd_testkit::serial_host(&src, store);
    // A verifying build checks its cache hits in a compiler built with or
    // without debug assertions, as CI's release-built checked conformance
    // run does (`Packages::verify_own`).
    let packages = Packages {
        cache_verification: if verify {
            CacheVerification::Always
        } else {
            CacheVerification::TrustValidated
        },
        verify_own: verify,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "own", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// Each edit changes one answer that the unit of `reader` depends on, so it
/// is emitted again.
#[test]
fn an_edit_that_changes_a_loan_leaves_no_stale_unit() {
    for (before, after, reader) in [
        // `touch` starts writing its cell.
        (
            include_str!("programs/loan_facts/instance_read.hd"),
            include_str!("programs/loan_facts/instance_write.hd"),
            "own/main/touch",
        ),
        // `bump` starts writing `ORIGIN`, which `peek` refers to: the
        // binding becomes an object, which `peek`'s reference crosses.
        (
            include_str!("programs/loan_facts/object_read.hd"),
            include_str!("programs/loan_facts/object_write.hd"),
            "own/main/peek",
        ),
        // `main` converts a second type to `*mut dyn Bump`, which `poke`'s
        // receiver may then hold.
        (
            include_str!("programs/loan_facts/dyn_one.hd"),
            include_str!("programs/loan_facts/dyn_two.hd"),
            "own/main/poke",
        ),
    ] {
        let cold = build(&hd_testkit::warm_std_store(), after, false);
        for verify in [false, true] {
            let store = hd_testkit::warm_std_store();
            build(&store, before, verify);
            let warm = build(&store, after, verify);
            assert!(
                warm.counters.units_emitted.iter().any(|p| p == reader),
                "{reader}'s unit is not emitted again: {:?}",
                warm.counters.units_emitted
            );
            assert!(warm.wasm == cold.wasm, "{reader}: not a cold build's");
        }
    }
}

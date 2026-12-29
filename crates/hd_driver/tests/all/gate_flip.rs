//! A cached body is keyed by every gate input of the pipeline's steps
//! (#3300, `hd_driver::opt`): two builds that share one store and differ
//! in one gate never share an owned body, and the second build's module
//! is the one a build with a store of its own makes.

use hd_base::{EngineTarget, OptLevel};
use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

fn build(store: &dyn CacheStore, packages: &Packages<'_>) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", include_str!("gate_flip.hd"));
    let host = hd_testkit::serial_host(&src, store);
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "gate", packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// Another engine, the dev level, the release profile and a checked build:
/// each, built after the others in one store, owns bodies again and emits
/// what a cold build of its gates emits.
#[test]
fn each_gate_flip_misses_the_shared_store() {
    let base = || Packages {
        target: EngineTarget::Wasmtime,
        level: OptLevel::Optimized,
        build_profile: BuildProfile::Checked,
        ..Packages::default()
    };
    let store = hd_testkit::warm_std_store();
    let cold = build(&store, &base());
    assert!(!cold.counters.bodies_owned.is_empty());
    let again = build(&store, &base());
    assert_eq!(again.counters.bodies_owned, Vec::<String>::new());
    let flips = [
        Packages {
            target: EngineTarget::V8,
            ..base()
        },
        Packages {
            level: OptLevel::Dev,
            ..base()
        },
        Packages {
            build_profile: BuildProfile::Release,
            ..base()
        },
        Packages {
            checked: true,
            ..base()
        },
    ];
    for (n, gate) in flips.iter().enumerate() {
        let warm = build(&store, gate);
        assert!(
            !warm.counters.bodies_owned.is_empty(),
            "flip {n}: a hit on another gate's bodies"
        );
        let fresh = build(&hd_testkit::warm_std_store(), gate);
        assert!(
            warm.wasm == fresh.wasm,
            "flip {n}: not a cold build's module"
        );
    }
}

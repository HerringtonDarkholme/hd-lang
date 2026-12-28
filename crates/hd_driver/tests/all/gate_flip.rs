//! A cached body is keyed by every gate input of the pipeline's steps
//! (#3300, `hd_driver::opt::steps`): two builds that share one store and differ
//! in one gate never share an owned body, and the second build's module
//! is the one a build with a store of its own makes.

use hd_cache::CacheStore;
use hd_driver::opt::passes::{OPTIMIZED_WASMTIME, Pipeline};
use hd_driver::{BuildProfile, Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

#[derive(Clone, Copy)]
struct Gate {
    pipeline: &'static Pipeline,
    profile: BuildProfile,
    checked: bool,
}

fn build(store: &dyn CacheStore, gate: Gate) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", include_str!("gate_flip.hd"));
    let host = hd_testkit::serial_host(&src, store);
    let packages = Packages {
        pipeline: Some(gate.pipeline),
        build_profile: gate.profile,
        checked: gate.checked,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "gate", &packages, &goal);
    assert!(out.wasm.is_some(), "{}", out.render());
    out
}

/// Each flag of the release wasmtime pipeline cleared, the release
/// profile and a checked build: each, built after the others in one
/// store, owns bodies again and emits what a cold build of its gates
/// emits.
#[test]
fn each_gate_flip_misses_the_shared_store() {
    let store = hd_testkit::warm_std_store();
    let base = Gate {
        pipeline: &OPTIMIZED_WASMTIME,
        profile: BuildProfile::Checked,
        checked: false,
    };
    let cold = build(&store, base);
    assert!(!cold.counters.bodies_owned.is_empty());
    let again = build(&store, base);
    assert_eq!(again.counters.bodies_owned, Vec::<String>::new());
    let all = OPTIMIZED_WASMTIME.flags;
    let mut flips = Vec::new();
    for bit in (0..32).map(|b| 1u32 << b).filter(|f| all & f != 0) {
        let pipeline: &'static Pipeline = Box::leak(Box::new(Pipeline {
            flags: all & !bit,
            ..OPTIMIZED_WASMTIME
        }));
        flips.push((format!("without flag {bit:#x}"), Gate { pipeline, ..base }));
    }
    let release = Gate {
        profile: BuildProfile::Release,
        ..base
    };
    flips.push(("the release profile".into(), release));
    flips.push((
        "a checked build".into(),
        Gate {
            checked: true,
            ..base
        },
    ));
    for (name, gate) in flips {
        let warm = build(&store, gate);
        assert!(
            !warm.counters.bodies_owned.is_empty(),
            "{name}: a hit on another gate's bodies"
        );
        let fresh = build(&hd_testkit::warm_std_store(), gate);
        assert!(warm.wasm == fresh.wasm, "{name}: not a cold build's module");
    }
}

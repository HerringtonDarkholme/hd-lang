//! A module cycle's statement order (spec 10 "Order Inside A Cycle") is
//! stored: a warm build reads it. The order itself is the stage cases of
//! `tests/cases/init-cycles/`.

use hd_driver::{Goal, build};
use hd_project::MemorySources;

#[test]
fn a_warm_build_reads_the_order_of_a_module_cycle() {
    let store = hd_testkit::warm_std_store();
    let mut src = MemorySources::default();
    for (path, text) in [
        ("log/mod.hd", include_str!("programs/init_cycle_run/log.hd")),
        (
            "main.hd",
            include_str!("programs/init_cycle_run/two/main.hd"),
        ),
        (
            "shop/catalog.hd",
            include_str!("programs/init_cycle_run/two/catalog.hd"),
        ),
        (
            "shop/prices.hd",
            include_str!("programs/init_cycle_run/two/prices.hd"),
        ),
    ] {
        src.insert(path, text);
    }
    crate::add_facades(&mut src);
    let run = || {
        let host = hd_testkit::serial_host(&src, &store);
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = build(&host, "app", &goal);
        assert!(out.diags.is_empty(), "{}", out.render());
        out
    };
    let (cold, warm) = (run(), run());
    assert_ne!(cold.counters.computed("InitOrder"), 0);
    assert_eq!(warm.counters.computed("InitOrder"), 0);
    assert!(cold.wasm.is_some());
    assert_eq!(warm.wasm, cold.wasm);
}

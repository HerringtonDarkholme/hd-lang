//! A check of a generic call cycle reads no body that it checked before
//! (`types.generic.polymorphic-recursion`): the units' joined summaries say all.
//! Its edits, and the depth limit of a build, are
//! `crates/hd_command/tests/command/tests/deep_types.hd`.
//!
//! This stays in Rust: the work report does not count the bodies that a run
//! decodes.

use hd_driver::sched::SerialOrder;
use hd_driver::{Executor, Goal, Host, build};
use hd_project::MemorySources;

#[test]
fn a_check_of_a_call_cycle_across_files_decodes_no_body() {
    let growing = include_str!("../../../hd_command/tests/command/programs/deep_types/cycle_a.hd");
    let plain = growing.replace("eat([xs]", "eat(xs");
    assert_ne!(growing, plain);
    let store = hd_testkit::warm_std_store();
    for (a, errors) in [(plain.as_str(), false), (growing, true)] {
        let mut src = MemorySources::default();
        src.insert(
            "main.hd",
            include_str!("../../../hd_command/tests/command/programs/deep_types/cycle_main.hd"),
        );
        src.insert("a.hd", a);
        src.insert(
            "b.hd",
            include_str!("../../../hd_command/tests/command/programs/deep_types/cycle_b.hd"),
        );
        // Cold, then warm with its jobs in another order.
        for order in [SerialOrder::Priority, SerialOrder::Shuffled(41)] {
            let host = Host {
                executor: Executor::Serial(order),
                ..hd_testkit::serial_host(&src, &store)
            };
            let out = build(&host, "app", &Goal::Analyze);
            assert_eq!(out.diags.has_errors(), errors, "{}", out.render());
            assert_eq!(out.counters.bodies_decoded, 0);
            assert!(out.counters.tir_decoded.is_empty());
        }
    }
}

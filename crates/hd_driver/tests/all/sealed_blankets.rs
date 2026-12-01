//! Sealed blankets (`trait.target.sealed-blanket`): impl selection tests
//! a blanket head once per goal of its trait on a concrete type (the
//! solver memoizes a goal), and a trait with no blanket pays no test.
use std::fmt::Write as _;

use hd_driver::{Executor, Goal, Host, NoClock, build};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

/// `k` structs, each with its own impl of `Get` and a function calling
/// it, so each call is a goal of its own; `Get` has an `Integer` blanket
/// beside them when `blanket`.
fn calls(k: usize, blanket: bool) -> MemorySources {
    let mut src = String::from("use std.num.Integer\n\ntrait Get:\n    fn get(self) -> i32\n");
    if blanket {
        src.push_str("\nimpl[N < Integer] Get for N:\n    fn get(self) -> i32: 7\n");
    }
    for i in 0..k {
        let _ = write!(
            src,
            "\nstruct S{i}:\n    v: i32\n\nimpl Get for S{i}:\n    fn get(self) -> i32: self.v\n\nfn call{i}(s: S{i}) -> i32: s.get()\n"
        );
    }
    src.push_str("\npub fn main() -> void:\n    pass\n");
    let mut sources = MemorySources::default();
    sources.insert("main.hd", &src);
    sources
}

fn tests(k: usize, blanket: bool) -> u64 {
    let src = calls(k, blanket);
    let store = crate::warm_store();
    let host = Host {
        std: hd_testkit::std_library(),
        render_tir: &[],
        sources: &src,
        store: &store,
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    let (out, n) = hd_types::work::count_blanket_tests(|| build(&host, "app", &Goal::Analyze));
    assert!(out.diags.is_empty(), "{k} {blanket}: {}", out.render());
    n
}

#[test]
fn a_trait_without_a_sealed_blanket_tests_none_and_one_with_tests_it_per_goal() {
    // The first build checks the std parts the program reads; the warm
    // store keeps them for the measured builds.
    tests(0, false);
    let plain = [tests(0, false), tests(100, false), tests(1_000, false)];
    assert_eq!(plain, [0; 3], "no blanket: tests at 0, 100 and 1,000 calls");
    let counts = [tests(0, true), tests(100, true), tests(1_000, true)];
    assert_eq!(
        counts,
        [0, 100, 1_000],
        "one blanket: tests at 0, 100 and 1,000 goals"
    );
}

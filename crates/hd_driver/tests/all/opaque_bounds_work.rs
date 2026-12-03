//! The opaque-bound walk visits each opaque-bearing type node once: its
//! visited set is a hash set, so a result type with n opaque parts costs
//! O(n), not O(n^2) (#2597).
use hd_driver::{Executor, Goal, Host, NoClock, build};
use hd_project::MemorySources;
use hd_sched::SerialOrder;
use std::fmt::Write as _;

/// A function whose result is a tuple of `width` opaque types.
fn source(width: usize) -> String {
    let mut out = String::from("fn wide() -> (");
    for i in 0..width {
        out.push_str(if i == 0 {
            "impl Display"
        } else {
            ", impl Display"
        });
    }
    out.push_str(
        "):
    (",
    );
    for i in 0..width {
        write!(out, "{}{i}", if i == 0 { "" } else { ", " }).unwrap();
    }
    out.push_str(
        ")
pub fn main() -> void $ Console:
    _ := wide()
",
    );
    out
}

fn work(width: usize) -> u64 {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", &source(width));
    let store = hd_cache::MemoryStore::default();
    let host = Host {
        std: hd_testkit::std_library(),
        render_tir: &[],
        sources: &sources,
        store: &store,
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    let (out, work) = hd_check::work::count_scan_work(|| build(&host, "app", &Goal::Analyze));
    assert!(!out.diags.has_errors(), "{}", out.render());
    work
}

#[test]
fn opaque_bound_walk_is_linear_in_the_opaque_parts() {
    let (small, large) = (work(16), work(64));
    eprintln!("opaque bounds: 16 -> {small}, 64 -> {large}");
    assert!(small > 0);
    assert!(large <= 5 * small, "{small} -> {large}");
}

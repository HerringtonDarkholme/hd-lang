//! Repeated map reads inspect disjoint intervals, rather than rescanning
//! the growing prefix of the body for every read (#2927).

use std::fmt::Write as _;

fn work(reads: usize) -> u64 {
    let mut source = String::from(
        "use std.meta.inline\n@inline(.Never)\n\
         fn sum(values: &Map[i32, i32], key: i32) -> i32:\n    let total = +0\n",
    );
    for _ in 0..reads {
        let _ = writeln!(source, "    total += values.get(key).unwrap_or(+0)");
    }
    source.push_str(
        "    total\n\npub fn main() -> void $ Console:\n    \
         values := {+1: +2}\n    println(sum(&values, +1))\n",
    );
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", &source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let (out, work) = hd_wasm::work::count_map_probes(|| {
        hd_driver::build_packages(
            &host,
            "app",
            &hd_driver::Packages {
                level: hd_driver::OptLevel::Optimized,
                build_profile: hd_driver::BuildProfile::Release,
                ..Default::default()
            },
            &hd_driver::Goal::Program {
                entry: "main".into(),
            },
        )
    });
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some(), "no map-read module");
    work
}

#[test]
fn repeated_map_reads_inspect_linear_statement_work() {
    let (base, small, large) = (work(0), work(100), work(1000));
    eprintln!("map probe work: n=0 {base}, n=100 {small}, n=1000 {large}");
    assert!(small > base, "the generated reads must query probe reuse");
    assert!(
        large - small <= 10 * (small - base),
        "n=0 {base}, n=100 {small}, n=1000 {large}"
    );
}

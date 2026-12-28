//! The link of a test program in chunks (`docs/compiler/engines-and-test-runner.md`
//! §19.1), which joins what each chunk's thread reports. What `hd test` builds and
//! runs is in `crates/hd_command/tests/command/tests/{test_plan,test_cmd}.hd`,
//! and what it lists is stage cases (`test-plan/`).

use hd_driver::{ChunkPrice, Executor, Goal, Host, Packages, build_packages};
use hd_project::MemorySources;
use std::fmt::Write;

/// A package of `modules` test modules of 20 cases each, every module with
/// five functions of its own that its cases call (#2035's generator).
fn generated(modules: usize) -> MemorySources {
    let mut src = MemorySources::default();
    for m in 0..modules {
        let mut text = String::from("use std.testing.assert_equal\n\n");
        for f in 0..5 {
            writeln!(text, "fn f{f}(x: i32) -> i32: x * {} + {m}", f + 2).unwrap();
        }
        text.push_str("\ntests:\n");
        for c in 0..20 {
            let f = c % 5;
            writeln!(
                text,
                "    it(\"m{m} case {c}\"):\n        assert_equal(f{f}(+{c}), +{c} * {} + {m})",
                f + 2
            )
            .unwrap();
        }
        src.insert(&format!("m{m}/m.hd"), &text);
    }
    src
}

/// A split link appends each report in chunk order, then sorts each list
/// once across the whole program. Repeated names count in every chunk. Stays
/// in Rust: the work report counts neither the sorts nor the bytes copied.
#[test]
fn split_link_moves_programs_and_sorts_each_list_once() {
    let src = generated(10);
    let compile = |jobs| {
        let store = hd_testkit::warm_std_store();
        let host = Host {
            executor: Executor::Pool(jobs),
            ..hd_testkit::serial_host(&src, &store)
        };
        let packages = Packages {
            test_chunks: Some(ChunkPrice {
                page: 10_000,
                relink: 0,
            }),
            ..Packages::default()
        };
        let goal = Goal::Tests {
            module: None,
            filter: None,
        };
        let out = build_packages(&host, "app", &packages, &goal);
        assert!(out.diags.is_empty(), "{}", out.render());
        out
    };
    let one = compile(1);
    assert!(one.chunks.len() > 1 && one.chunks.iter().all(|c| !c.is_empty()));
    let expected = &one.counters;
    assert!(!expected.units_emitted.is_empty() && expected.units_emitted.is_sorted());
    for out in [&one, &compile(8), &compile(14)] {
        assert_eq!(out.chunks, one.chunks);
        assert_eq!(out.counters.units_emitted, expected.units_emitted);
        assert_eq!(out.counters.link_sorts, 1, "one sort of the units");
        assert_eq!(out.counters.copied_output_bytes, 0);
    }
}

//! The effect summaries of supplied tuple traversals do not grow with the
//! width of the tuple. Their results are a stage case
//! (`tests/cases/tuple-structure/`).

use hd_driver::{BuildProfile, Goal, Host, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

#[test]
fn tuple_effect_summaries_borrow_small_and_shared_wide_operands() {
    let store = hd_testkit::warm_std_store();
    // Exercise small and shared-wide instances. The separate scale test
    // also builds 4,096 fields and checks verifier work, not elapsed time.
    for (width, source) in [
        (
            2,
            include_str!("programs/supplied_tuple_specialize/summary_2.hd"),
        ),
        (
            32,
            include_str!("programs/supplied_tuple_specialize/summary_32.hd"),
        ),
        (
            128,
            include_str!("programs/supplied_tuple_specialize/summary_128.hd"),
        ),
        (
            2048,
            include_str!("programs/supplied_tuple_specialize/summary_2048.hd"),
        ),
    ] {
        let mut sources = MemorySources::default();
        sources.insert("main.hd", source);
        let host = Host {
            render_tir: &["app/main/ordered"],
            ..hd_testkit::serial_host(&sources, &store)
        };
        let out = build_packages(
            &host,
            "app",
            &Packages {
                build_profile: BuildProfile::Release,
                level: OptLevel::Optimized,
                verify_own: true,
                ..Packages::default()
            },
            &Goal::Fixture {
                modules: vec!["main".into()],
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        let owned = &out.own_text["app/main/ordered"].text;
        let summary = owned.lines().find(|line| line.starts_with("summary "));
        eprintln!("tuple width {width}: {summary:?}");
        assert!(
            summary.is_some_and(|line| line.contains("borrows [$0 $1]")
                && !line.contains("writes")
                && !line.contains("kept [$")),
            "width {width}: {owned}"
        );
    }
}

//! The least common type at every site (spec 04 "Least Common Type",
//! `types.lct.*`) and the narrower join of a generic call's arguments
//! (`types.generic.infer.join`). Valid joins build and run on V8
//! (`host/run.ts`); a value that does not join is `no-common-type`,
//! reported once at that value.

use hd_diag::Code;
use hd_driver::{Goal, Output, build};
use hd_project::MemorySources;

fn built(main: &str, goal: &Goal) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", main);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    build(&host, "app", goal)
}

/// The diagnostic codes of a program checked without running.
fn codes_of(main: &str) -> Vec<Code> {
    let out = built(main, &Goal::Analyze);
    out.diags
        .content_order()
        .into_iter()
        .map(|i| out.diags.code[i])
        .collect()
}

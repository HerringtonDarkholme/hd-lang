//! The layout recorder does nothing when off ([`hd_layout::replay`]): a
//! link ends with one relaxed load, and leaves no link pending and no
//! recording behind. Only the self-host harness turns recording on, in a
//! process of its own.
use hd_driver::{Goal, Packages, build_packages};
use hd_project::MemorySources;

#[test]
fn a_link_with_recording_off_records_nothing() {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", "");
    sources.insert(
        "shape.hd",
        "pub enum Shape:\n    Dot\n    Box(i64, i64)\n\npub fn area(s: Shape) -> i64:\n    match s:\n        .Dot => 0\n        .Box(w, h) => w * h\n",
    );
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let goal = Goal::Fixture {
        modules: vec!["shape".into()],
    };
    assert!(!hd_layout::replay::recording());
    let out = build_packages(&host, "app", &Packages::default(), &goal);
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some(), "the fixture links: {}", out.render());
    assert!(
        hd_layout::replay::take_pending().is_empty(),
        "no link pending"
    );
    assert!(
        hd_layout::replay::take_recorded().is_empty(),
        "no recording"
    );
}

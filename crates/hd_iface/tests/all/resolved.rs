//! Items of real source, which the front stage resolves: these tests read
//! what it gives, through the codec that the driver reads it with.

/// The interface of a unit `app` of the one module `text`, which reports
/// nothing.
pub(super) fn stored(text: &str) -> Vec<u8> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("src/lib.hd", text);
    let store = hd_testkit::warm_std_store();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = hd_driver::build(&host, "app", &hd_driver::Goal::Analyze);
    assert!(out.diags.is_empty(), "{text}: {}", out.render());
    let unit = out.ifaces.iter().find(|(unit, _)| unit == "app");
    let (_, items) = unit.expect("the run builds the unit");
    items.to_vec()
}

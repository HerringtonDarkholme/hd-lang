//! The checks of whole runs of the driver that are in hd
//! (`selfhost/src/checks`), each in an instance of its own.

#[test]
fn the_checks_in_hd_hold() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    hd_testkit::stages::run_checks(&tests);
}

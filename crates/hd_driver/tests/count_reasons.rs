//! The count operations of the audited benchmarks, by reason, for the gate of
//! `tools/src/conservative_site_files.hd`, which runs this and reads what it writes
//! to the folder `HD_CORPUS_OUT` (`selfhost/src/cases/reasons.hd`).

#[test]
#[ignore = "the conservative-site gate runs it"]
fn count_reasons() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let folder = std::env::var("HD_CORPUS_OUT").ok();
    let found = hd_testkit::stages::count_reasons(&root, folder.as_deref());
    println!("{}", found.unwrap_or_else(|why| panic!("{why}")));
}

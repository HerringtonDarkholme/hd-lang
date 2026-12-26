//! The work of heap growth. That no program calls an init of the allocator
//! is the stage cases `tests/cases/linked-functions/a-program-that-*-allocat*`.

use hd_driver::{Goal, Packages, build_packages};

/// Instrument the production scan in the supplied std source, so the
/// generated heap-growth test counts work without adding runtime counters.
#[test]
fn heap_growth_does_not_rescan_the_occupied_prefix() -> Result<(), String> {
    let allocator = include_str!("../../../../lib/std/rt/alloc.hd");
    let site = "while page_number < known && run < count:\n";
    assert_eq!(allocator.matches(site).count(), 1, "one production scan");
    let instrumented = allocator
        .replace(site, &format!("{site}        scan_count += 1\n"))
        .replacen(
            "let table: usize = 0",
            "let scan_count: usize = 0\nlet table: usize = 0",
            1,
        )
        + "\npub fn scan_steps() -> usize: scan_count\n";
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt/alloc.hd", &instrumented);
    sources.insert(
        "rt_tests/allocator_scan.hd",
        include_str!("allocator_scan.hd"),
    );
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
        let out = build_packages(
            &host,
            "std",
            &Packages {
                level,
                build_profile: if level == hd_driver::OptLevel::Dev {
                    hd_driver::BuildProfile::Checked
                } else {
                    hd_driver::BuildProfile::Release
                },
                std_leaf: Some("rt_tests/allocator_scan.hd"),
                ..Packages::default()
            },
            &Goal::Program {
                entry: "rt_tests.allocator_scan".into(),
            },
        );
        if out.diags.has_errors() {
            return Err(out.render());
        }
        let path =
            hd_testkit::Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "allocator-scan-growth.wasm");
        std::fs::write(&path, out.wasm.ok_or("no allocator scan module")?)
            .map_err(|e| e.to_string())?;
        // cost: one Node process for the fixed generated width cases; scan work
        // is measured inside the guest rather than inferred from wall time.
        let ran = hd_testkit::node::command()
            .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
            .arg(&path)
            .output()
            .map_err(|e| e.to_string())?;
        if !ran.status.success() {
            return Err(format!(
                "{}{}",
                String::from_utf8_lossy(&ran.stdout),
                String::from_utf8_lossy(&ran.stderr)
            ));
        }
        println!("{}", String::from_utf8_lossy(&ran.stdout));
    }
    Ok(())
}

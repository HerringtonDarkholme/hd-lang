//! Exercise stable removal and count actual allocations and compaction work.
use hd_driver::{Goal, Packages, build_packages};

#[test]
#[ignore = "#3125: object layout allocations increased by forty bytes"]
fn ordered_object_removal_has_linear_work_for_unique_and_duplicate_keys() -> Result<(), String> {
    let json = &hd_testkit::demote_module_doc(include_str!("../../../../lib/std/encoding/json.hd"));
    let scan = include_str!("programs/json_object_remove/scan_anchor.hd");
    let start = json
        .find(include_str!(
            "programs/json_object_remove/compact_anchor.hd"
        ))
        .ok_or("compaction method")?;
    let (prefix, suffix) = json.split_at(start);
    let compact_end = suffix
        .find(include_str!("programs/json_object_remove/keys_anchor.hd"))
        .ok_or("keys after compaction")?;
    assert_eq!(
        prefix
            .matches(include_str!("programs/json_object_remove/impl_anchor.hd"))
            .count(),
        1
    );
    assert_eq!(
        suffix[..compact_end].matches(scan).count(),
        1,
        "one compaction scan"
    );
    let instrumented_json = include_str!("programs/json_object_remove/imports.hd").to_owned()
        + &prefix.replace(
            include_str!("programs/json_object_remove/impl_anchor.hd"),
            include_str!("programs/json_object_remove/impl_counter.hd"),
        )
        + &suffix.replacen(
            scan,
            include_str!("programs/json_object_remove/scan_counted.hd"),
            1,
        )
        + include_str!("programs/json_object_remove/hooks.hd");
    let alloc = include_str!("../../../../lib/std/rt/alloc.hd");
    for marker in [
        include_str!("programs/json_object_remove/alloc_anchor.hd"),
        include_str!("programs/json_object_remove/alloc_entry.hd"),
        include_str!("programs/json_object_remove/class_entry.hd"),
    ] {
        assert_eq!(
            alloc.matches(marker).count(),
            1,
            "allocation counter hook: {marker}"
        );
    }
    let instrumented_alloc = alloc
        .replacen(
            include_str!("programs/json_object_remove/alloc_anchor.hd"),
            include_str!("programs/json_object_remove/alloc_counter.hd"),
            1,
        )
        .replace(
            include_str!("programs/json_object_remove/alloc_entry.hd"),
            include_str!("programs/json_object_remove/alloc_counted.hd"),
        )
        .replace(
            include_str!("programs/json_object_remove/class_entry.hd"),
            include_str!("programs/json_object_remove/class_counted.hd"),
        )
        + include_str!("programs/json_object_remove/alloc_query.hd");
    let mut sources = hd_testkit::std_sources();
    sources.insert("encoding/json.hd", &instrumented_json);
    sources.insert("rt/alloc.hd", &instrumented_alloc);
    sources.insert(
        "rt_tests/json_object_remove.hd",
        include_str!("json_object_remove.hd"),
    );
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
        let out = build_packages(
            &host,
            "std",
            &Packages {
                level,
                build_profile: hd_driver::BuildProfile::Checked,
                std_leaf: Some("rt_tests/json_object_remove.hd"),
                ..Packages::default()
            },
            &Goal::Program {
                entry: "rt_tests.json_object_remove".into(),
            },
        );
        if out.diags.has_errors() {
            return Err(out.render());
        }
        let path =
            hd_testkit::Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "json-object-remove.wasm");
        std::fs::write(&path, out.wasm.ok_or("no object test module")?)
            .map_err(|e| e.to_string())?;
        // cost: one Node process for each of two fixed pipelines; guest counters measure the work.
        let ran = hd_testkit::node::command()
            .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
            .arg(&path)
            .output()
            .map_err(|e| e.to_string())?;
        assert!(
            ran.status.success(),
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        let output = String::from_utf8(ran.stdout).map_err(|e| e.to_string())?;
        println!("{level:?}: {output}");
        assert_eq!(output.lines().count(), 4);
    }
    Ok(())
}

//! What a program compiled in this process does under `hd`, and how this
//! process reads std: both take functions of the compiler, so they are not
//! among the tests of `tests/command`.

use std::process::Command;

use hd_testkit::Scratch;

/// A compiler-generated runtime import must survive the real CLI preflight,
/// not only direct runtime instantiation. The HD body is the existing stage.
#[test]
fn compiled_path_dialect_fact_runs_through_wasm_cli_preflight()
-> Result<(), Box<dyn std::error::Error>> {
    use hd_driver::{BuildProfile, Goal, OptLevel, Packages};
    let source = include_str!(
        "../../../hd_driver/tests/cases/intrinsics/host-path-dialect-is-a-lazy-fact.hd"
    );
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt_tests/command_path_fact.hd", source);
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let root = Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), "runtime-path-fact-preflight");
    std::fs::create_dir_all(&root)?;
    let engines = [
        ("node", hd_driver::EngineTarget::V8),
        #[cfg(feature = "wasmtime")]
        ("wasmtime", hd_driver::EngineTarget::Wasmtime),
    ];
    for (engine, target) in engines {
        let out = hd_driver::build_packages(
            &host,
            "std",
            &Packages {
                target,
                level: OptLevel::Dev,
                checked: true,
                build_profile: BuildProfile::Checked,
                std_leaf: Some("rt_tests/command_path_fact.hd"),
                ..Packages::default()
            },
            &Goal::Program {
                entry: "rt_tests.command_path_fact".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        let file = root.join(format!("path-fact-{engine}.wasm"));
        std::fs::write(&file, out.wasm.ok_or("no program")?)?;
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
            .env("HD_CACHE", root.join("cache"))
            .arg(&file)
            .args([
                "--engine",
                engine,
                "--cap",
                "Env=false",
                "--cap",
                "Sys=false",
                "--time-limit",
                "10s",
            ])
            .output()?;
        assert_eq!(
            ran.status.code(),
            Some(i32::from(cfg!(windows))),
            "{engine}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert!(ran.stdout.is_empty(), "{engine}: {:?}", ran.stdout);
        assert!(ran.stderr.is_empty(), "{engine}: {:?}", ran.stderr);
    }
    Ok(())
}

const STALE_STD_MAIN: &str = include_str!("../command/programs/stale_std/main.hd");
const STD_SOURCE_TEST: &str = "run::std_sources_rejects_an_edited_module";

/// `std_sources` reads and rejects an edited `meta.hd` before the driver is
/// constructed (#3153). `tests/std_override.hd` has the same of `hd`.
#[test]
fn std_sources_rejects_an_edited_module() {
    if std::env::var_os("HD_STALE_STD_HARNESS_CHILD").is_some() {
        let mut sources = hd_testkit::std_sources();
        sources.insert("rt_tests/stale_source.hd", STALE_STD_MAIN);
        let store = hd_cache::MemoryStore::default();
        let host = hd_testkit::serial_host(&sources, &store);
        let out = hd_driver::build(&host, "std", &hd_driver::Goal::Analyze);
        println!("{}", hd_driver::messages(&out).join("\n"));
        assert_eq!(
            out.counters.modules_checked.len(),
            0,
            "no dependent checker"
        );
        assert!(out.wasm.is_none());
        std::process::exit(if out.diags.has_errors() { 101 } else { 0 });
    }
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "stale-std");
    let std = root.join("std");
    hd_testkit::copy_std_fixture(&std).expect("copy matching SDK");
    let path = std.join("meta.hd");
    let original = std::fs::read(&path).expect("original module");
    let edited = [&original[..], b"\n"].concat();
    std::fs::write(&path, &edited).expect("stale module");
    let out = Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", STD_SOURCE_TEST, "--nocapture"])
        .env("HD_STALE_STD_HARNESS_CHILD", "1")
        .env("HD_STD", &std)
        .output()
        .expect("run the stale std consumer");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(101), "{text}");
    assert_eq!(text.matches("std module meta.hd").count(), 1, "{text}");
    let digest = |bytes: &[u8]| format!("digest {:032x}", hd_project::content_stamp(bytes).0);
    for required in [
        format!("expected {}", digest(&original)),
        format!("found {}", digest(&edited)),
        "reinstall the release".to_owned(),
    ] {
        assert!(text.contains(&required), "missing {required}: {text}");
    }
    assert!(!text.contains("panicked"), "{text}");
}

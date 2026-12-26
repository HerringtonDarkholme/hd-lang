//! The tests of the `hd` command that are hd programs: the package
//! `tests/command`, whose tests start the `hd` built with this binary.

use std::path::Path;

/// Runs `hd test` in `tests/command`. The tests share the images and std's
/// entries that the Rust tests share ([`crate::shared`]). `HD_COMMAND_TESTS`
/// names the files to run, without their `.hd`; unset, all of them run.
///
/// cost: one `hd test`, whose workers run its test cases side by side, or one
/// for each file that is named.
#[test]
fn the_tests_of_the_command_pass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/command");
    let cache = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-cache");
    let shared = crate::shared();
    // Some of them count the work of a command.
    crate::counted_images(&cache);
    let engine = if cfg!(feature = "wasmtime") {
        "wasmtime"
    } else {
        "node"
    };
    // For the tests that change std: a folder of the std that `hd` was made with.
    let sdk = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-std");
    hd_testkit::copy_std_fixture(&sdk).expect("a copy of std");
    let verifies = if cfg!(debug_assertions) { "yes" } else { "no" };
    let named = std::env::var("HD_COMMAND_TESTS").unwrap_or_default();
    let mut runs: Vec<Option<String>> = named
        .split_whitespace()
        .map(|name| Some(format!("tests/{name}.hd")))
        .collect();
    if runs.is_empty() {
        runs.push(None);
    }
    let mut failed = String::new();
    // cost: one command for each file that is named.
    for file in runs {
        let mut command = crate::hd_cmd(&root, &cache);
        if cfg!(feature = "wasmtime") {
            // Some of them build a C library.
            command.env("HD_TESTED_RUSTC", hd_testkit::cdylib::rustc());
        }
        let out = command
            // Unasked, it takes only the cores that the images' making left free.
            .env("HD_JOBS", crate::cores())
            .env("HD_TESTED", env!("CARGO_BIN_EXE_hd"))
            .env("HD_TESTED_ENGINE", engine)
            .env("HD_TESTED_VERIFIES", verifies)
            .env("HD_TESTED_OBJECTS", &shared.objects)
            .env("HD_TESTED_IMAGES", &shared.images)
            .env("HD_TESTED_STD", sdk.path())
            .args(["test", "--engine", engine])
            .args(file)
            .output()
            .expect("run hd test");
        if !out.status.success() {
            failed += &String::from_utf8_lossy(&out.stdout);
            failed += &String::from_utf8_lossy(&out.stderr);
        }
    }
    assert!(failed.is_empty(), "{failed}");
}

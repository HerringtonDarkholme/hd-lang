//! The tests of the `hd` command that are hd programs: the package
//! `tests/command`, whose tests start the `hd` built with this binary.

use std::path::Path;

/// Runs `hd test` in `tests/command`. The tests share the images and std's
/// entries that the Rust tests share ([`crate::shared`]). `HD_COMMAND_TESTS`
/// names the files to run, without their `.hd`; unset, all of them run.
///
/// cost: one `hd test`, whose workers run its test cases side by side, or one
/// for each file that is named, one for every two cores at once: many cases
/// wait for a time limit or another process, so a file alone leaves cores idle.
#[test]
fn the_tests_of_the_command_pass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/command");
    let cache = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-cache");
    let shared = crate::shared();
    // Some of them count the work of a command.
    crate::counted_images(&cache);
    let engine = if cfg!(native_engine) {
        "native"
    } else if cfg!(feature = "wasmtime") {
        "wasmtime"
    } else {
        "node"
    };
    // For the tests that change std: a folder of the std that `hd` was made with.
    let sdk = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-std");
    hd_testkit::copy_std_fixture(&sdk).expect("a copy of std");
    let std_objects = crate::std_objects();
    let verifies = if cfg!(debug_assertions) { "yes" } else { "no" };
    let named = std::env::var("HD_COMMAND_TESTS").unwrap_or_default();
    let files: Vec<String> = named
        .split_whitespace()
        .map(|name| format!("tests/{name}.hd"))
        .collect();
    // What the run of a file, or of all of them, printed if it failed.
    let run = |file: Option<&String>| {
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
            .env("HD_TESTED_STD_OBJECTS", &std_objects)
            .env("HD_TESTED_STD", sdk.path())
            .args(["test", "--engine", engine])
            .args(file)
            .output()
            .expect("run hd test");
        let printed = [out.stdout, out.stderr].concat();
        (!out.status.success()).then(|| String::from_utf8_lossy(&printed).into_owned())
    };
    let left = std::sync::Mutex::new(files.iter());
    let next = || left.lock().expect("the files").next();
    let failed: String = if files.is_empty() {
        run(None).into_iter().collect()
    } else {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let worker = || std::iter::from_fn(next).filter_map(|file| run(Some(file)));
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..cores.div_ceil(2))
                .map(|_| scope.spawn(|| worker().collect::<String>()))
                .collect();
            let printed = workers.into_iter().map(|w| w.join().expect("the runs"));
            printed.collect()
        })
    };
    assert!(failed.is_empty(), "{failed}");
}

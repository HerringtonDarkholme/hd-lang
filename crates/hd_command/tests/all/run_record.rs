//! A run record (#3342) holds where each entry the last run in one
//! directory read lies, so a warm run reads no index page for it. Another
//! directory over the same cache can write an owned form again under the
//! same key, after its declarations changed; the first directory's record
//! still names the old bytes. Their reader checks the declarations they
//! were made under, so the stale location costs a recompute and the build
//! is a clean build's.

use std::path::Path;
use std::time::{Duration, Instant};

use hd_testkit::Scratch;

const MAIN: &str = include_str!("programs/run_record/main.hd");
const COPY: &str = include_str!("programs/run_record/inner_copy.hd");
const DROP: &str = include_str!("programs/run_record/inner_drop.hd");

/// A package `shop` whose `keep` takes an `Inner`, which `inner` declares.
fn package(name: &str, inner: &str, main: &str) -> Scratch {
    let root = Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(
        root.join("hd.toml"),
        "[package]\nname = \"shop\"\n\n[capabilities]\nConsole = true\n",
    )
    .expect("hd.toml");
    std::fs::write(root.join("src/main.hd"), main).expect("main");
    std::fs::write(root.join("src/inner.hd"), inner).expect("inner");
    root
}

/// `hd build` in `root` over the cache `cache`, killed after two minutes,
/// tracing to `trace` when given; the debug Wasm it wrote.
fn build(root: &Path, cache: &Path, trace: Option<&Path>) -> Vec<u8> {
    let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    command
        .env("HD_CACHE", crate::shared_images(cache))
        .env_remove("HD_JOBS")
        .env_remove("HD_ENGINE")
        .env_remove("HD_TRACE")
        .current_dir(root)
        .arg("build")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(trace) = trace {
        command.env("HD_TRACE", trace);
    }
    let mut child = command.spawn().expect("run hd");
    let deadline = Instant::now() + Duration::from_mins(2);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("hd build overran two minutes in {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0), "hd build in {}", root.display());
    std::fs::read(root.join("build/debug/shop.wasm")).expect("wasm")
}

#[test]
fn a_location_another_directory_wrote_again_costs_a_recompute_not_wrong_output() {
    let cache = Scratch::new(env!("CARGO_TARGET_TMPDIR"), "run-record-cache");
    let first = package("run-record-first", COPY, MAIN);
    let second = package("run-record-second", DROP, MAIN);
    build(&first, &cache, None);
    // `Inner` stops being `Copy` here: `keep`'s owned form, under the same
    // key, is made again and stored at a new place.
    build(&second, &cache, None);
    let edited = MAIN.replace("println(\"$", "println(\"n=$");
    assert_ne!(edited, MAIN);
    std::fs::write(first.join("src/inner.hd"), DROP).expect("inner");
    std::fs::write(first.join("src/main.hd"), &edited).expect("main");
    let trace = first.join("trace.json");
    let warm = build(&first, &cache, Some(&trace));
    // The record named the forms made for the old `Inner`; read and
    // refused, they were made again, beside the edited `main`. Through
    // the index alone, only `main` would be.
    let trace = std::fs::read_to_string(&trace).expect("trace");
    let owned = trace.matches("\"collect: own passes\"").count();
    assert!(
        owned > 1,
        "{owned} bodies owned: the record's forms were not read"
    );
    let clean = package("run-record-clean", DROP, &edited);
    assert_eq!(warm, build(&clean, &clean.cache(), None), "warm == clean");
}

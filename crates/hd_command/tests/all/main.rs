//! Every `hd` command test except the CLI conformance runner, linked once. They
//! spawn `hd` as a child process, so none shares process state with another.
//! `cli_conformance.rs` stays a separate target: it judges the whole CLI tier
//! against `KNOWN_FAILURES.tsv` and runs its own worker pool.

#[path = "../support/std_lines.rs"]
mod std_lines;
#[path = "../support/tree_sum.rs"]
mod tree_sum;
use std_lines::normalize_std_lines;

/// Gives a test's cache the object store all these tests share, and returns it.
/// Only compiled, content-addressed objects are shared, as in `cli_conformance`,
/// so std is prepared once instead of once per test. A test that reads the store
/// calls `own_objects` first. A cache that cannot hold the link keeps its own store.
/// They share the stages' native images too, which a fresh cache would spend
/// about 4 CPU seconds on: an image is named by its module and the engine.
fn shared_objects<P: AsRef<std::path::Path>>(cache: P) -> P {
    static SHARED: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let shared = SHARED.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hd-shared-objects");
        let _ = std::fs::remove_dir_all(&dir);
        for name in ["obj", "native/stages"] {
            std::fs::create_dir_all(dir.join(name)).expect("shared object store");
        }
        dir
    });
    for name in ["obj", "native/stages"] {
        let link = cache.as_ref().join(name);
        if std::fs::symlink_metadata(&link).is_err() {
            let _ = std::fs::create_dir_all(link.parent().expect("a cache's entry"));
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(shared.join(name), link);
            // A Windows account without the right to make links keeps its own store.
            #[cfg(windows)]
            let _ = std::os::windows::fs::symlink_dir(shared.join(name), link);
        }
    }
    cache
}

/// Gives a test's cache an object store of its own, for a test that counts what
/// a build checks or publishes.
fn own_objects(cache: &std::path::Path) {
    std::fs::create_dir_all(cache.join("obj")).expect("test cache");
}

/// `hd` in `root` over the cache `cache`, whose object store all these tests
/// share, with none of the caller's `HD_JOBS`, `HD_ENGINE` or `HD_WAT`.
fn hd_cmd(root: &std::path::Path, cache: &std::path::Path) -> std::process::Command {
    let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    command
        .env("HD_CACHE", shared_objects(cache))
        .env_remove("HD_JOBS")
        .env_remove("HD_ENGINE")
        .env_remove("HD_WAT")
        .env_remove("HD_PROFILE")
        .current_dir(root);
    command
}

/// `hd ARGS` in `root` over the cache `cache`.
fn hd_cached(
    root: &std::path::Path,
    cache: &std::path::Path,
    args: &[&str],
) -> std::process::Output {
    hd_cmd(root, cache).args(args).output().expect("run hd")
}

/// `hd ARGS` in `root`, over the cache beside it (`root.cache`).
fn hd(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    hd_cmd(root, &root.with_extension("cache"))
        .args(args)
        .output()
        .expect("run hd")
}

mod affected;
mod build_wat;
#[cfg(feature = "wasmtime")]
mod c_providers;
mod cache_gc;
mod check_cmd;
mod claims_concurrent;
mod dbg;
mod deps;
mod doc_data;
mod doc_links;
mod doc_name;
mod doc_tests;
#[cfg(all(unix, feature = "wasmtime"))]
mod durable_faults;
#[cfg(all(unix, feature = "wasmtime"))]
mod durable_runs;
mod edit_script;
#[cfg(unix)]
mod fifo;
mod fixing;
mod fmt_links;
mod host_traits;
#[cfg(unix)]
mod http_server;
mod install;
mod instance_cache_edit;
#[cfg(unix)]
mod interrupt_signal;
#[cfg(unix)]
mod metrics_fixtures;
#[cfg(feature = "wasmtime")]
mod native_companion;
#[cfg(feature = "wasmtime")]
mod native_parity;
mod native_profile;
mod node_host_exit;
mod panic_frames;
mod property_tests;
mod reproducible_build;
mod resource_limits;
mod run;
mod run_record;
mod same_size_edit;
#[cfg(feature = "wasmtime")]
mod selfhost;
#[cfg(unix)]
mod signals;
mod spread_position;
mod stat_manifest;
mod test_bodies;
mod test_cmd;
mod test_env;
mod test_only_uses;
mod tests_block_items;
#[cfg(feature = "wasmtime")]
mod wasmtime_engine;
mod work_report;

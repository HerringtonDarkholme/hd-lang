//! Every `hd` command test except the CLI conformance runner, linked once. They
//! spawn `hd` as a child process, so none shares process state with another.
//! `cli_conformance.rs` stays a separate target: it judges the whole CLI tier
//! against `KNOWN_FAILURES.tsv` and runs its own worker pool.

#[path = "../support/std_lines.rs"]
mod std_lines;
#[cfg(unix)]
#[path = "../support/tree_sum.rs"]
mod tree_sum;
use std_lines::normalize_std_lines;

/// Gives a test's cache the object store and the images of the compiler's own
/// programs that all these tests share, and returns it. Only compiled,
/// content-addressed files are shared, as in `cli_conformance`, so std is
/// prepared once instead of once per test. A test that reads the store calls
/// `own_objects` first. A cache that cannot hold a link keeps its own.
fn shared_objects<P: AsRef<std::path::Path>>(cache: P) -> P {
    static OBJECTS: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let objects = OBJECTS.get_or_init(|| shared_folder("hd-shared-objects"));
    link(cache.as_ref(), "obj", objects);
    shared_images(cache.as_ref());
    cache
}

/// Gives a test's cache the images of the compiler's own programs that all
/// these tests share, and returns it. With Wasmtime each is a native compile,
/// 5 s of processor time in a cache that has none.
fn shared_images<P: AsRef<std::path::Path>>(cache: P) -> P {
    static IMAGES: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let images = IMAGES.get_or_init(|| shared_folder("hd-shared-images"));
    link(cache.as_ref(), "native/stages", images);
    cache
}

/// Copies the tree at `from` to `to`, but for its links: a cache links the
/// images that the tests share, as each run does itself.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("type");
        if kind.is_dir() {
            copy_tree(&entry.path(), &target);
        } else if !kind.is_symlink() {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// An empty folder `name` for this run of the tests.
fn shared_folder(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("shared folder");
    dir
}

/// Links `name` in `cache` to `shared`, unless it is there.
fn link(cache: &std::path::Path, name: &str, shared: &std::path::Path) {
    let link = cache.join(name);
    if std::fs::symlink_metadata(&link).is_err() {
        let _ = std::fs::create_dir_all(link.parent().expect("a cache's entry"));
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(shared, link);
        // A Windows account without the right to make links keeps its own.
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_dir(shared, link);
    }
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
#[cfg(feature = "wasmtime")]
mod stage_work;
#[cfg(feature = "wasmtime")]
mod stage_work_collection;
mod stat_manifest;
mod test_bodies;
mod test_cmd;
mod test_env;
mod test_only_uses;
mod tests_block_items;
#[cfg(feature = "wasmtime")]
mod wasmtime_engine;
mod work_report;

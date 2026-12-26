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

/// What these tests share: compiled files alone, each named by its contents.
struct Shared {
    /// The object store, with std's entries.
    objects: std::path::PathBuf,
    /// The images of the compiler's own programs.
    images: std::path::PathBuf,
    /// The images that [`shared`] made.
    made: Vec<std::path::PathBuf>,
}

/// [`Shared`], made by the first test that asks: a build of a small program
/// leaves the images that nearly every command needs, and std's entries.
///
/// cost: about 40 s of processor time with an unoptimized `hd`, on every core
/// at once. In a test's own cache one thread makes the images, since `hd` asks
/// for the cores that the other tests leave.
fn shared() -> &'static Shared {
    static SHARED: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    SHARED.get_or_init(|| {
        let mut shared = Shared {
            objects: shared_folder("hd-shared-objects"),
            images: shared_folder("hd-shared-images"),
            made: Vec::new(),
        };
        prime(&shared, false);
        // A later command adds the images of other programs here.
        shared.made = std::fs::read_dir(&shared.images)
            .expect("shared images")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|e| e != "lock"))
            .collect();
        shared
    })
}

/// Builds a small program into `shared` on every core, with its work counted
/// or not. Whether that succeeds is for the tests to say.
fn prime(shared: &Shared, counted: bool) {
    let name = if counted { "prime-counted" } else { "prime" };
    let dir = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(dir.join("src")).expect("dir");
    let manifest = "[package]\nname = \"prime\"\n\n[capabilities]\nConsole = true\n";
    std::fs::write(dir.join("hd.toml"), manifest).expect("write");
    let program = include_str!("programs/prints_ok.hd");
    std::fs::write(dir.join("src/main.hd"), program).expect("write");
    let cache = dir.cache();
    link(&cache, "obj", &shared.objects);
    link(&cache, "native/stages", &shared.images);
    let mut command = hd_testkit::node::child(env!("CARGO_BIN_EXE_hd"));
    if counted {
        command.env("HD_WORK", dir.join("work.json"));
    }
    command
        .env("HD_CACHE", &cache)
        .env("HD_JOBS", cores())
        .env_remove("HD_ENGINE")
        .current_dir(&dir)
        .arg("build")
        .output()
        .expect("run hd");
}

/// Every core, as `HD_JOBS` takes it.
fn cores() -> String {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .to_string()
}

/// Gives a test's cache the object store and the images that all these tests
/// share, as `cli_conformance` does, and returns it, so std is compiled once
/// instead of once per test. A test that reads the store calls
/// `own_objects` first. A cache that cannot hold a link keeps its own.
fn shared_objects<P: AsRef<std::path::Path>>(cache: P) -> P {
    link(cache.as_ref(), "obj", &shared().objects);
    shared_images(cache)
}

/// Gives a test's cache the images that all these tests share, and returns
/// it. With Wasmtime each is a native compile: 15 s of processor time for a
/// check in a cache that has none, and 35 s for a build.
fn shared_images<P: AsRef<std::path::Path>>(cache: P) -> P {
    link(cache.as_ref(), "native/stages", &shared().images);
    cache
}

/// [`shared_images`] for a test whose commands count their work: with Wasmtime
/// such a command runs images that count their instructions, made here.
fn counted_images<P: AsRef<std::path::Path>>(cache: P) -> P {
    static COUNTED: std::sync::Once = std::sync::Once::new();
    let shared = shared();
    if cfg!(feature = "wasmtime") {
        COUNTED.call_once(|| prime(shared, true));
    }
    shared_images(cache)
}

/// Puts the front stage's image in a cache that is to have a folder of images
/// of its own, for a test of what commands leave there: they make every image
/// but the largest.
fn own_images(cache: &std::path::Path) {
    let own = cache.join("native/stages");
    std::fs::create_dir_all(&own).expect("images");
    for image in &shared().made {
        let name = image.file_name().expect("an image's name");
        if name.to_string_lossy().starts_with("front-") {
            std::fs::copy(image, own.join(name)).expect("copy the image");
        }
    }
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
mod launcher;
mod lsp;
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

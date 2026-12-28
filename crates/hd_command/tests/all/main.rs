//! Every `hd` command test, linked once. They spawn `hd` as a child process, so
//! none shares process state with another. Those that are hd programs lie in
//! `tests/command`; `in_hd` runs them. The CLI conformance cases have a
//! runner of their own, `hd-tools.sh cli-conformance`.

/// What these tests share: compiled files alone, each named by its contents.
struct Shared {
    /// The object store, with std's entries.
    objects: std::path::PathBuf,
    /// The images of the compiler's own programs.
    images: std::path::PathBuf,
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
        let shared = Shared {
            objects: shared_folder("hd-shared-objects"),
            images: shared_folder("hd-shared-images"),
        };
        take_images(&shared.images);
        prime(&shared, false, &[]);
        shared
    })
}

/// Copies into `images` the images that this `hd` made in the cache of the
/// repository's tools (`scripts/hd-tools.sh`), whose names are their keys, so a
/// CI job makes each once. An older image may be another `hd`'s.
fn take_images(images: &std::path::Path) {
    let modified = |path: &std::path::Path| path.metadata().and_then(|m| m.modified()).ok();
    let hd = modified(env!("CARGO_BIN_EXE_hd").as_ref());
    let tools = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tools-cache/native/stages"
    );
    for entry in std::fs::read_dir(tools).into_iter().flatten().flatten() {
        let from = entry.path();
        if from.extension().is_some_and(|e| e == "cwasm") && modified(&from) > hd {
            // One that is gone by now is made again.
            let _ = std::fs::copy(&from, images.join(entry.file_name()));
        }
    }
}

/// Builds a small program into `shared` on every core, with its work counted
/// or not. `args` are more of the build's. Whether that succeeds is for the
/// tests to say.
fn prime(shared: &Shared, counted: bool, args: &[&str]) {
    let name = if counted { "prime-counted" } else { "prime" };
    let dir = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    std::fs::create_dir_all(dir.join("src")).expect("dir");
    let manifest = "[package]\nname = \"prime\"\n\n[capabilities]\nConsole = true\n";
    std::fs::write(dir.join("hd.toml"), manifest).expect("write");
    let program = include_str!("../command/programs/prints_ok.hd");
    std::fs::write(dir.join("src/main.hd"), program).expect("write");
    let cache = dir.cache();
    link(&cache, "obj", &shared.objects);
    link(&cache, "native/stages", &shared.images);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_hd"));
    if counted {
        command.env("HD_WORK", dir.join("work.json"));
    }
    command
        .env("HD_CACHE", &cache)
        .env("HD_JOBS", cores())
        .env_remove("HD_ENGINE")
        .current_dir(&dir)
        .arg("build")
        .args(args)
        .output()
        .expect("run hd");
}

/// A store that has std's entries and those of one small program, which no test
/// writes to: a clean build starts from a copy of it.
///
/// cost: two builds of a small program, whose images are there.
fn std_objects() -> std::path::PathBuf {
    let of = Shared {
        objects: shared_folder("hd-std-objects"),
        images: shared().images.clone(),
    };
    for args in [&[][..], &["--release", "--format", "wasm"]] {
        prime(&of, false, args);
    }
    of.objects
}

/// Every core, as `HD_JOBS` takes it.
fn cores() -> String {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .to_string()
}

/// Gives a test's cache the object store and the images that all these tests
/// share, as the CLI conformance runner does, and returns it, so std is compiled once
/// instead of once per test. A cache that cannot hold a link keeps its
/// own.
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
        COUNTED.call_once(|| prime(shared, true, &[]));
    }
    shared_images(cache)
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

/// `hd` in `root` over the cache `cache`, whose object store all these tests
/// share, with none of the caller's `HD_JOBS`, `HD_ENGINE` or `HD_WAT`.
fn hd_cmd(root: &std::path::Path, cache: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_hd"));
    command
        .env("HD_CACHE", shared_objects(cache))
        .env_remove("HD_JOBS")
        .env_remove("HD_ENGINE")
        .env_remove("HD_WAT")
        .env_remove("HD_PROFILE")
        .current_dir(root);
    command
}

/// `hd ARGS` in `root`, over the cache beside it (`root.cache`).
#[cfg(feature = "wasmtime")]
fn hd(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    hd_cmd(root, &root.with_extension("cache"))
        .args(args)
        .output()
        .expect("run hd")
}

#[cfg(feature = "wasmtime")]
#[test]
fn hd_stages_override_checks_version_and_runs_altered_stage() {
    use hd_stages::{MANIFEST, Program, StageDir, format_manifest};
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "stages-override");
    let stages = scratch.join("stages");
    let dev = StageDir::dev().expect("checkout stages");
    dev.copy_to(&stages, &Program::RUN, "0.0.1").expect("copy");
    let file = scratch.join("main.hd");
    std::fs::write(&file, "pub fn main() -> void: pass\n").expect("write");
    let run = |cache: &std::path::Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
            .args(["check", &file.to_string_lossy()])
            .env("HD_STAGES", &stages)
            .env("HD_CACHE", cache)
            .output()
            .expect("run hd")
    };
    let wrong = run(&scratch.join("wrong-cache"));
    assert_eq!(wrong.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("from hd 0.0.1"));
    // Append a valid Wasm custom section `"hd.test"` to `front.wasm`, update the
    // manifest, and confirm `hd` runs the altered stage file (even when `hd_native`
    // holds a different built-in `front`) under a fresh `.cwasm` cache key.
    let mut front = dev.read(Program::Front).expect("front");
    front.extend_from_slice(b"\0\x09\x07hd.test*");
    std::fs::write(stages.join("front.wasm"), &front).expect("write front");
    let front_hash = hd_base::hash128(&front);
    let entries: Vec<_> = Program::RUN
        .into_iter()
        .map(|p| {
            let h = if p == Program::Front {
                front_hash
            } else {
                dev.hash(p).expect("hash")
            };
            (p.file_name(), h)
        })
        .collect();
    std::fs::write(stages.join(MANIFEST), format_manifest("", &entries)).expect("manifest");
    let cache = scratch.join("altered-cache");
    let ok = run(&cache);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let key = hd_run_wasmtime::stage_key(false).expect("stage key");
    let (_, expected) = Program::Front.image_key(key, front_hash);
    assert!(
        cache.join("native/stages").join(&expected).is_file(),
        "missing {expected}"
    );
}

mod in_hd;
#[cfg(feature = "wasmtime")]
mod native_companion;
#[cfg(feature = "wasmtime")]
mod native_parity;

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
        prime(&shared, false, &["build"]);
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
        if from.extension().is_some_and(|e| e == "native") && modified(&from) > hd {
            // One that is gone by now is made again.
            let _ = std::fs::copy(&from, images.join(entry.file_name()));
        }
    }
}

/// Runs `hd ARGS` on a small program into `shared` on every core. With
/// `verified` its work is counted and what it builds is verified, as
/// `src/linear.hd` of the package `tests/command` has it. Whether that succeeds
/// is for the tests to say.
fn prime(shared: &Shared, verified: bool, args: &[&str]) {
    let name = if verified { "prime-verified" } else { "prime" };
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
    if verified {
        command
            .env("HD_WORK", dir.join("work.json"))
            .env("HD_VERIFY", "1");
    }
    command
        .env("HD_CACHE", &cache)
        .env("HD_JOBS", jobs(1, 1))
        .env_remove("HD_ENGINE")
        .current_dir(&dir)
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
    for args in [&["build"][..], &["build", "--release", "--format", "wasm"]] {
        prime(&of, false, args);
    }
    of.objects
}

/// [`std_objects`] for the commands that verify what they build, whose entries
/// have other keys. The runs that make it count their work, so with the native engine
/// they leave the images that count their instructions, which every test that
/// counts a command's work takes. Without that engine no test counts any.
///
/// cost: two runs of a small program, and a native compile of each stage, about
/// 25 s of processor time.
fn verified_objects() -> std::path::PathBuf {
    let of = Shared {
        objects: shared_folder("hd-verified-objects"),
        images: shared().images.clone(),
    };
    if cfg!(feature = "native") {
        for args in [&["run"][..], &["run", "--release"]] {
            prime(&of, true, args);
        }
    }
    of.objects
}

/// The compiler's programs with their images, as a release has them
/// (`HD_STAGES`): those that [`shared`] made, but the lexer's, so that a test
/// sees a command make one. Node runs no image.
///
/// cost: a copy of each program, 32 MB in all, and of the images.
fn released() -> Option<hd_testkit::Scratch> {
    if cfg!(not(feature = "native")) {
        return None;
    }
    let dir = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "released-stages");
    let stages = hd_stages::StageDir::dev().expect("checkout stages");
    let version = env!("CARGO_PKG_VERSION");
    (stages.copy_to(&dir, &hd_stages::Program::RUN, version)).expect("the programs");
    copy_images(&dir, |program| program != "driver");
    Some(dir)
}

/// Copies the shared images of the programs that `wanted` names into `to`.
///
/// cost: one look at each shared image, of which there are a dozen.
fn copy_images(to: &std::path::Path, wanted: impl Fn(&str) -> bool) {
    std::fs::create_dir_all(to).expect("the images' folder");
    for entry in std::fs::read_dir(&shared().images).expect("the shared images") {
        let from = entry.expect("an image").path();
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        // A name is the program's, `-` and the image's key.
        let program = name.rsplit_once('-').map_or("", |(program, _)| program);
        if name.ends_with(".native") && wanted(program) {
            std::fs::copy(&from, to.join(&*name)).expect("a copy");
        }
    }
}

/// `threads` for every `cores` of this machine, as `HD_JOBS` takes it.
fn jobs(threads: usize, cores: usize) -> String {
    let all = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    (all * threads).div_ceil(cores).to_string()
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
/// it. With the native engine each is a native compile: 15 s of processor time for a
/// check in a cache that has none, and 35 s for a build.
fn shared_images<P: AsRef<std::path::Path>>(cache: P) -> P {
    link(cache.as_ref(), "native/stages", &shared().images);
    cache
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
#[cfg(feature = "native")]
fn hd(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    hd_cmd(root, &root.with_extension("cache"))
        .args(args)
        .output()
        .expect("run hd")
}

#[cfg(feature = "native")]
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
    // holds a different built-in `front`) under a fresh `.native` cache key.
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
    // The run is not about the image of the program `hd`.
    copy_images(&cache.join("native/stages"), |program| program == "hd");
    let ok = run(&cache);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let key = hd_host::stage_key(false).expect("stage key");
    let (_, expected) = Program::Front.image_key(key, front_hash);
    assert!(
        cache.join("native/stages").join(&expected).is_file(),
        "missing {expected}"
    );
}

#[cfg(feature = "native")]
#[test]
fn hd_stage_images_ships_native_without_wasm() {
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "stage-images-no-wasm");
    let shipped = scratch.join("shipped");
    // Reuse the suite's prebuilt `.native` images so `hd --stage-images` only
    // verifies them and writes `hd-stages.manifest` (no redundant 5s compile).
    copy_images(&shipped, |_| true);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
        .args(["--stage-images", &shipped.to_string_lossy()])
        .output()
        .expect("run hd --stage-images");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(shipped.join(hd_stages::MANIFEST).is_file());
    let mut native_count = 0usize;
    let mut has_frames = false;
    for entry in std::fs::read_dir(&shipped).expect("read shipped dir") {
        let name = entry.expect("entry").file_name();
        let name = name.to_string_lossy();
        assert!(
            !name.ends_with(".wasm"),
            "shipped dir must hold no .wasm: {name}"
        );
        if name.ends_with(".native") {
            native_count += 1;
            if name.starts_with("frames-") {
                has_frames = true;
            }
        }
    }
    assert!(native_count > 0, "expected .native stage images");
    assert!(has_frames, "expected frames-*.native stage image");
    let file = scratch.join("hello.hd");
    std::fs::write(
        &file,
        "pub fn main() -> void $ Console:\n    println(\"ok\")\n",
    )
    .expect("write");
    let cache = scratch.join("fresh-cache");
    let ran = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
        .args(["--engine", "native", &file.to_string_lossy()])
        .env("HD_STAGES", &shipped)
        .env("HD_CACHE", &cache)
        .output()
        .expect("run hd");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "ok\n");
    assert!(
        !cache.join("native/stages").exists(),
        "hd compiled a stage image on the fly despite shipped lib/stages"
    );
    // `HD_WORK` compiles metered stage images from `.wasm` modules, which
    // shipped `lib/stages/` omits: it must refuse with a message naming
    // `HD_STAGES` and `target/stages` (never "install a complete hd release").
    let work_file = scratch.join("work.json");
    let metered = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
        .args(["check", &file.to_string_lossy()])
        .env("HD_STAGES", &shipped)
        .env("HD_CACHE", scratch.join("metered-cache"))
        .env("HD_WORK", &work_file)
        .output()
        .expect("run hd with HD_WORK");
    assert!(
        !metered.status.success(),
        "HD_WORK must fail when .wasm modules are absent"
    );
    let stderr = String::from_utf8_lossy(&metered.stderr);
    assert!(stderr.contains("HD_STAGES"), "{stderr}");
    assert!(stderr.contains("target/stages"), "{stderr}");
    assert!(
        !stderr.contains("install a complete hd release"),
        "stale error message: {stderr}"
    );
}

/// The program that serves a test case's sockets is in a release too: the first
/// use of one, in an empty cache, compiles no image. An image of another key under
/// its name is not run: `hd` makes its own.
#[cfg(all(feature = "native", unix))]
#[test]
fn a_release_serves_sockets_without_a_compile() {
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "served-image");
    let shipped = scratch.join("shipped");
    copy_images(&shipped, |program| program != "served");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
        .args(["--stage-images", &shipped.to_string_lossy()])
        .env("HD_CACHE", shared_objects(scratch.join("release-cache")))
        .output()
        .expect("run hd --stage-images");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    let served = |dir: &std::path::Path| -> Vec<std::path::PathBuf> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                name.starts_with("served-") && name.ends_with(".native")
            })
            .collect()
    };
    let [image] = &served(&shipped)[..] else {
        panic!("a release holds one image of the serving program");
    };
    let package = scratch.join("package");
    std::fs::create_dir_all(package.join("src")).expect("src");
    std::fs::create_dir_all(package.join("tests")).expect("tests");
    for (file, text) in [
        (
            "hd.toml",
            "[package]\nname = \"first\"\n\n[dev-capabilities]\nNet = [\"127.0.0.1\"]\n",
        ),
        ("src/lib.hd", ""),
        (
            "tests/first.hd",
            "use std.net.Net\n\nit(\"listens\"):\n    \
             listener := $.use(Net).listen!(\"127.0.0.1\", 0).unwrap()\n    \
             _ := listener.close()\n",
        ),
    ] {
        std::fs::write(package.join(file), text).expect("write");
    }
    let test = |cache: &std::path::Path| {
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_hd"))
            .args(["test", "--engine", "native"])
            .current_dir(&package)
            .env("HD_STAGES", &shipped)
            .env("HD_CACHE", cache)
            .output()
            .expect("run hd test");
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(said.contains("1 passed; 0 failed"), "{said}{ran:?}");
    };
    let fresh = scratch.join("fresh-cache");
    test(&fresh);
    assert!(
        !fresh.join("native/stages").exists(),
        "hd compiled an image that the release holds"
    );
    let whole = std::fs::read(image).expect("the image");
    let other = hd_run::artifact::with_key(whole, hd_base::hash128(b"another hd"));
    std::fs::write(image, other.expect("a whole image")).expect("write");
    let refused = scratch.join("refused-cache");
    test(&refused);
    assert_eq!(served(&refused.join("native/stages")).len(), 1);
}

#[test]
fn hd_jobs_one_runs_a_ten_thousand_call_chain_in_check_fmt_and_repl() {
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "ten-thousand-call-chain");
    let chain = ".f()".repeat(10_000);
    let source = format!(
        "struct S:\n    v: i64\n\nimpl S:\n    fn f(self) -> S:\n        self\n\npub fn main() -> void:\n    s := S {{ v: 0 }}\n    let _ = s{chain}\n"
    );
    let file = scratch.join("chain.hd");
    std::fs::write(&file, &source).expect("write chain.hd");
    let cache = scratch.join("cache");

    let run = |args: &[&str]| {
        hd_cmd(&scratch, &cache)
            .env("HD_JOBS", "1")
            .args(args)
            .output()
            .expect("run hd")
    };

    let checked = run(&["check", "chain.hd"]);
    assert!(
        checked.status.success(),
        "hd check failed: {}",
        String::from_utf8_lossy(&checked.stderr)
    );

    let formatted = run(&["fmt", "chain.hd"]);
    assert!(
        formatted.status.success(),
        "hd fmt failed: {}",
        String::from_utf8_lossy(&formatted.stderr)
    );

    let session = scratch.join("session.in");
    let script = format!(
        "struct S:\n    v: i64\n\nimpl S:\n    fn f(self) -> S:\n        self\n\ns := S {{ v: 0 }}\nlet _ = s{chain}\n"
    );
    std::fs::write(&session, &script).expect("write session.in");
    let repl = run(&["--repl", "session.in"]);
    assert!(
        repl.status.success(),
        "hd --repl failed: {}",
        String::from_utf8_lossy(&repl.stderr)
    );
}

#[cfg(feature = "native")]
#[test]
fn standalone_build_reuse_moved_scopes_denied_and_host_packages() {
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "standalone-e2e");
    let pkg = scratch.join("pkg");
    let elsewhere = scratch.join("elsewhere");
    let outside = scratch.join("outside.txt");
    std::fs::create_dir_all(pkg.join("src")).expect("src");
    std::fs::create_dir_all(pkg.join("data")).expect("data");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::fs::write(pkg.join("data/msg.txt"), "from-pkg-data").expect("msg");
    std::fs::write(&outside, "secret").expect("outside");
    std::fs::write(
        pkg.join("hd.toml"),
        "[package]\nname = \"demo\"\n\n[capabilities]\nArgs = true\nConsole = true\nFsRead = [\"data/\"]\n",
    )
    .expect("hd.toml");
    std::fs::write(
        pkg.join("src/main.hd"),
        include_str!("../command/programs/standalone/reads_one_file.hd"),
    )
    .expect("main.hd");

    let cache = scratch.join("cache");
    let run_hd = |cwd: &std::path::Path, args: &[&str]| {
        hd_cmd(cwd, &cache).args(args).output().expect("run hd")
    };

    // 1. Debug `hd build --engine native` writes `demo.wasm` and no standalone
    //    executable; `--release` writes the standalone executable.
    let debug_built = run_hd(&pkg, &["build", "--engine", "native"]);
    assert!(
        debug_built.status.success(),
        "debug hd build failed:\n{}",
        String::from_utf8_lossy(&debug_built.stderr)
    );
    let exe_name = if cfg!(windows) { "demo.exe" } else { "demo" };
    assert!(pkg.join("build/debug/demo.wasm").is_file());
    assert!(!pkg.join("build/debug").join(exe_name).exists());

    let built = run_hd(&pkg, &["build", "--release", "--engine", "native"]);
    assert!(
        built.status.success(),
        "hd build failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let exe = pkg.join("build/release").join(exe_name);
    assert!(exe.is_file(), "missing standalone exe at {}", exe.display());

    // 2. Copying the standalone exe to another folder preserves its build-time
    //    resolved `FsRead = ["data/"]` scope (`cli.build.standalone.path-scopes`).
    let copied = elsewhere.join(exe_name);
    std::fs::copy(&exe, &copied).expect("copy standalone exe");
    let msg_path = pkg.join("data/msg.txt");
    let ok = std::process::Command::new(&copied)
        .current_dir(&elsewhere)
        .arg(&msg_path)
        .output()
        .expect("run copied exe ok");
    assert_eq!(ok.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&ok.stdout), "OK:from-pkg-data\n");

    let denied = std::process::Command::new(&copied)
        .current_dir(&elsewhere)
        .arg(&outside)
        .output()
        .expect("run copied exe denied");
    assert_eq!(denied.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&denied.stdout), "NOT_GRANTED\n");

    // 3. `hd run --release --engine native` reuses the standalone exe without
    //    writing a separate `demo.native` (`cli.run.native-release`).
    let ran = run_hd(
        &pkg,
        &[
            "run",
            "--release",
            "--engine",
            "native",
            "--",
            &msg_path.to_string_lossy(),
        ],
    );
    assert!(
        ran.status.success(),
        "hd run --release failed:\n{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "OK:from-pkg-data\n");
    assert!(
        !pkg.join("build/release/demo.native").exists(),
        "hd run --release must reuse build/release/{exe_name} instead of writing demo.native"
    );

    // 4. Total deny (`Env = false` in hd.toml) is computed by `denied.hd` at
    //    build time and refused at standalone startup with status 101.
    let deny_pkg = scratch.join("deny-pkg");
    std::fs::create_dir_all(deny_pkg.join("src")).expect("src");
    std::fs::write(
        deny_pkg.join("hd.toml"),
        "[package]\nname = \"denied\"\n\n[capabilities]\nConsole = true\nEnv = false\n",
    )
    .expect("hd.toml");
    std::fs::write(
        deny_pkg.join("src/main.hd"),
        include_str!("../command/programs/standalone/reads_home.hd"),
    )
    .expect("main.hd");
    let deny_built = run_hd(&deny_pkg, &["build", "--release", "--engine", "native"]);
    assert!(
        deny_built.status.success(),
        "deny build failed:\n{}",
        String::from_utf8_lossy(&deny_built.stderr)
    );
    let deny_exe = deny_pkg.join("build/release").join(if cfg!(windows) {
        "denied.exe"
    } else {
        "denied"
    });
    let deny_ran = std::process::Command::new(&deny_exe)
        .output()
        .expect("run denied exe");
    assert_eq!(deny_ran.status.code(), Some(101));
    let deny_err = String::from_utf8_lossy(&deny_ran.stderr);
    assert!(
        deny_err.contains("denied-capability") && deny_err.contains("Env"),
        "expected denied-capability Env message, got:\n{deny_err}"
    );

    // 5. A package with a JS-only `@host` trait is refused at `hd build` for
    //    standalone native output (`cli.build.standalone.host`).
    let js_pkg = scratch.join("js-host-pkg");
    std::fs::create_dir_all(js_pkg.join("src")).expect("src");
    std::fs::write(
        js_pkg.join("hd.toml"),
        "[package]\nname = \"jshost\"\n\n[host]\n\"main.Server\" = \"provider.ts\"\n\n[capabilities]\nConsole = true\n\"pkg.main.Server\" = true\n",
    )
    .expect("hd.toml");
    std::fs::write(
        js_pkg.join("provider.ts"),
        "export default { read() { return 7; }, async wait() { return 8; } };\n",
    )
    .expect("provider.ts");
    std::fs::write(
        js_pkg.join("src/main.hd"),
        include_str!("../command/programs/native_companion/main.hd"),
    )
    .expect("main.hd");
    let js_built = run_hd(&js_pkg, &["build", "--release", "--engine", "native"]);
    assert_eq!(js_built.status.code(), Some(101));
    let js_err = String::from_utf8_lossy(&js_built.stderr);
    assert!(
        js_err.contains("JavaScript provider") && js_err.contains("--format wasm"),
        "expected JS-only host refusal, got:\n{js_err}"
    );

    // 6. A program without the network has the runtime without it. One that
    //    imports `Net` has the whole runtime, and its sockets work.
    let net_pkg = scratch.join("net-pkg");
    std::fs::create_dir_all(net_pkg.join("src")).expect("src");
    std::fs::write(
        net_pkg.join("hd.toml"),
        "[package]\nname = \"net\"\n\n[capabilities]\nConsole = true\nNet = true\n",
    )
    .expect("hd.toml");
    std::fs::write(
        net_pkg.join("src/main.hd"),
        include_str!("../command/programs/standalone/listens.hd"),
    )
    .expect("main.hd");
    let net_built = run_hd(&net_pkg, &["build", "--release", "--engine", "native"]);
    assert!(
        net_built.status.success(),
        "hd build failed:\n{}",
        String::from_utf8_lossy(&net_built.stderr)
    );
    let net_exe = net_pkg
        .join("build/release")
        .join(if cfg!(windows) { "net.exe" } else { "net" });
    let listening = std::process::Command::new(&net_exe)
        .output()
        .expect("run net exe");
    assert_eq!(
        String::from_utf8_lossy(&listening.stdout),
        "LISTENING\n",
        "{}",
        String::from_utf8_lossy(&listening.stderr)
    );
    // Given the runtime without the network, it is refused when it is built.
    let offline = scratch.join("hd-runtime-min-offline");
    std::fs::write(&offline, "not read").expect("offline");
    let refused = hd_cmd(&net_pkg, &cache)
        .args(["build", "--release", "--engine", "native"])
        .env("HD_RUNTIME", &offline)
        .output()
        .expect("run hd");
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success() && why.contains("has none of them"),
        "{why}"
    );
    // A label of TLS's keys: TLS is the largest part of the network's providers.
    let has_tls = |exe: &std::path::Path| {
        let bytes = std::fs::read(exe).expect("read exe");
        bytes.windows(6).any(|at| at == b"tls13 ")
    };
    assert!(has_tls(&net_exe), "the whole runtime has TLS");
    assert!(!has_tls(&exe), "a runtime without the network has TLS");

    // 7. Package named `files`: standalone release build collides with
    //    `build/release/files/` and is refused cleanly in both orders.
    let single_exe = if cfg!(windows) { "a.exe" } else { "a" };
    for (label, single_first) in [("pkg-then-file", false), ("file-then-pkg", true)] {
        let fpkg = scratch.join(format!("files-{label}"));
        std::fs::create_dir_all(fpkg.join("src")).expect("src");
        std::fs::write(
            fpkg.join("hd.toml"),
            "[package]\nname = \"files\"\n\n[capabilities]\nConsole = true\n",
        )
        .expect("hd.toml");
        std::fs::write(
            fpkg.join("src/main.hd"),
            include_str!("../command/programs/standalone/prints_pkg.hd"),
        )
        .expect("main.hd");
        std::fs::write(
            fpkg.join("src/a.hd"),
            include_str!("../command/programs/standalone/prints_file.hd"),
        )
        .expect("a.hd");
        if single_first {
            let sf = run_hd(
                &fpkg,
                &["build", "--release", "--engine", "native", "src/a.hd"],
            );
            assert!(
                sf.status.success(),
                "{label} single-file failed:\n{}",
                String::from_utf8_lossy(&sf.stderr)
            );
            assert!(fpkg.join("build/release/files").join(single_exe).is_file());
        }
        let whole = run_hd(&fpkg, &["build", "--release", "--engine", "native"]);
        assert_eq!(whole.status.code(), Some(101), "{label} whole must fail");
        let werr = String::from_utf8_lossy(&whole.stderr);
        assert!(
            werr.contains("collides with the single-file build directory"),
            "{label}: {werr}"
        );
        if !single_first {
            let sf = run_hd(
                &fpkg,
                &["build", "--release", "--engine", "native", "src/a.hd"],
            );
            assert!(
                sf.status.success(),
                "{label} single-file after refusal failed:\n{}",
                String::from_utf8_lossy(&sf.stderr)
            );
        }
        assert!(fpkg.join("build/release/files").join(single_exe).is_file());
    }

    // 7. `HD_RUNTIME` pointing at a nonexistent file fails explicitly instead
    //    of silently falling through to a sibling `hd-runtime`.
    let bad_rt = scratch.join("no-such-runtime");
    let bad_built = hd_cmd(&pkg, &cache)
        .env("HD_RUNTIME", &bad_rt)
        .args(["build", "--release", "--engine", "native"])
        .output()
        .expect("run hd with bad HD_RUNTIME");
    assert_eq!(bad_built.status.code(), Some(101));
    let bad_err = String::from_utf8_lossy(&bad_built.stderr);
    assert!(
        bad_err.contains("HD_RUNTIME") && bad_err.contains("no-such-runtime"),
        "expected explicit HD_RUNTIME error, got:\n{bad_err}"
    );
}

mod in_hd;
#[cfg(feature = "native")]
mod native_companion;
#[cfg(feature = "native")]
mod native_parity;

//! A build writes the same module bytes in any directory (#2847): nothing
//! a build directory names reaches the module, as rustc's
//! `--remap-path-prefix` and Go's `-trimpath` keep it out of theirs. A
//! local package's host trait is named by its directory from the root
//! package (`module.host.package.local-identity`), so the program here
//! imports one from a path dependency.

use std::path::Path;

use hd_testkit::Scratch;

/// Writes `app`, which requires the `@host` trait of its path dependency
/// `sdk`, under `root`.
fn write_packages(root: &Path) {
    let files = [
        (
            "app/hd.toml",
            "[package]\nname = \"app\"\n[dependencies]\nsdk = { path = \"../sdk\" }\n\
             [capabilities]\nConsole = true\n\"dep.sdk.Server\" = true\n",
        ),
        (
            "app/src/main.hd",
            include_str!("programs/reproducible_build/main.hd"),
        ),
        (
            "sdk/hd.toml",
            "[package]\nname = \"sdk\"\n[host]\nServer = \"provider.mjs\"\n",
        ),
        (
            "sdk/src/lib.hd",
            include_str!("programs/reproducible_build/sdk.hd"),
        ),
    ];
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("package directory");
        std::fs::write(path, text).expect("package file");
    }
}

/// `hd build --format wasm ARGS` of `app` under `root`, with a cache and
/// object store of its own, so nothing one directory compiled reaches the
/// other; the module at `out` under `app/build`.
fn module(root: &Path, args: &[&str], out: &str) -> Vec<u8> {
    let app = root.join("app");
    let cache = root.join("cache");
    crate::own_objects(&cache);
    let built = crate::hd_cmd(&app, &cache)
        .env("HD_JOBS", "2")
        .arg("build")
        .args(["--format", "wasm"])
        .args(args)
        .output()
        .expect("run hd");
    assert_eq!(
        built.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    std::fs::read(app.join("build").join(out)).expect("the module")
}

/// The same package in two directories of different lengths gives the
/// same bytes, in dev and in release, and its module imports the local
/// package's host trait.
#[test]
fn one_package_in_two_directories_builds_the_same_bytes() {
    let base = env!("CARGO_TARGET_TMPDIR");
    let roots = [
        Scratch::new(base, "reproducible-a"),
        Scratch::new(base, "reproducible-build-in-a-longer-directory"),
    ];
    for root in &roots {
        write_packages(root);
    }
    for (args, out) in [
        (&[][..], "debug/app.wasm"),
        (&["--release"][..], "release/app.wasm"),
    ] {
        let [a, b] = [&roots[0], &roots[1]].map(|root| module(root, args, out));
        assert!(
            a.windows(7).any(|w| w == b"hd:pkg:"),
            "{out} imports the package host trait"
        );
        assert!(a == b, "{out} differs between the two directories");
    }
}

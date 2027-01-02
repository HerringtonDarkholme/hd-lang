//! The tests of the `hd` command that are hd programs: the package
//! `tests/command`, whose tests start the `hd` built with this binary.

use std::path::Path;

use hd_base::SliceSort as _;

/// Runs `hd test` in `tests/command`. The tests share the images and std's
/// entries that the Rust tests share ([`crate::shared`]). `HD_COMMAND_TESTS`
/// names the files to run, without their `.hd`; unset, all of them run.
/// `HD_COMMAND_SHARD=k/n` takes the `k`th of `n` parts of those.
///
/// cost: one `hd test`, whose workers run its test cases side by side. Files
/// that are not all of them are the tests of a copy of the package, so they too
/// are one program: a run for each file linked and compiled a program for each.
#[test]
fn the_tests_of_the_command_pass() {
    let whole = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/command");
    let part = part(&whole);
    let root = part.as_ref().map_or(&*whole, |part| part.path());
    let cache = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-cache");
    let shared = crate::shared();
    let released = crate::released();
    let engine = if cfg!(feature = "native") {
        "native"
    } else {
        "node"
    };
    // For the tests that change std: a folder of the std that `hd` was made with.
    let sdk = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-std");
    copy_std(&sdk).expect("a copy of std");
    let (std_objects, verified_objects) = std::thread::scope(|scope| {
        let std = scope.spawn(crate::std_objects);
        let verified = crate::verified_objects();
        (std.join().expect("std's entries"), verified)
    });
    let verifies = if cfg!(debug_assertions) { "yes" } else { "no" };
    let mut command = crate::hd_cmd(root, &cache);
    if cfg!(feature = "native") {
        // Some of them build a C library.
        command.env("HD_TESTED_RUSTC", hd_testkit::cdylib::rustc());
    }
    let out = command
        // Three workers for every two cores: many cases wait for a time limit
        // or another process. With one for each, 4 cores were busy 84% of the
        // time, and with this 93%; two for each came to 94%. Unasked, it takes
        // only the cores that the images' making left free.
        .env("HD_JOBS", crate::jobs(3, 2))
        .env("HD_TESTED", env!("CARGO_BIN_EXE_hd"))
        .env(
            "HD_TESTED_CHECKOUT",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
        )
        .env("HD_TESTED_ENGINE", engine)
        .env("HD_TESTED_VERIFIES", verifies)
        .env("HD_TESTED_OBJECTS", &shared.objects)
        .env("HD_TESTED_IMAGES", &shared.images)
        .env("HD_TESTED_STD_OBJECTS", &std_objects)
        .env("HD_TESTED_VERIFIED_OBJECTS", &verified_objects)
        .envs(
            released
                .iter()
                .map(|dir| ("HD_TESTED_RELEASED", dir.path())),
        )
        .env("HD_TESTED_STD", sdk.path())
        .args(["test", "--engine", engine])
        .output()
        .expect("run hd test");
    let printed = [out.stdout, out.stderr].concat();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&printed)
    );
}

/// A copy of the package `whole` whose tests are the files that
/// `HD_COMMAND_TESTS` and `HD_COMMAND_SHARD` choose, or `None` for all of them.
///
/// cost: a copy of the package, 600 small files.
fn part(whole: &Path) -> Option<hd_testkit::Scratch> {
    let given = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
    let (named, shard) = (given("HD_COMMAND_TESTS"), given("HD_COMMAND_SHARD"));
    if named.is_none() && shard.is_none() {
        return None;
    }
    let mut files: Vec<String> = match named {
        Some(named) => named
            .split_whitespace()
            .map(|n| format!("{n}.hd"))
            .collect(),
        None => std::fs::read_dir(whole.join("tests"))
            .expect("the tests")
            .map(|file| {
                file.expect("a test")
                    .file_name()
                    .into_string()
                    .expect("its name")
            })
            .collect(),
    };
    files.sort_stable();
    if let Some(shard) = shard {
        let parts = shard.split_once('/').map(|(k, n)| (k.parse(), n.parse()));
        let Some((Ok(k), Ok(n))) = parts else {
            panic!("HD_COMMAND_SHARD={shard} is not K/N");
        };
        let (k, n): (usize, usize) = (k, n);
        assert!(k < n, "HD_COMMAND_SHARD={shard} names no part");
        files = files.into_iter().skip(k).step_by(n).collect();
    }
    assert!(!files.is_empty(), "no test file is chosen");
    let part = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "command-tests-part");
    std::fs::copy(whole.join("hd.toml"), part.join("hd.toml")).expect("hd.toml");
    for folder in ["src", "programs", "scripts"] {
        copy(&whole.join(folder), &part.join(folder));
    }
    std::fs::create_dir(part.join("tests")).expect("tests");
    for file in files {
        let name = Path::new("tests").join(&file);
        std::fs::copy(whole.join(&name), part.join(&name)).expect(&file);
    }
    Some(part)
}

/// Copies to `to` the files of the std that `hd` was made with, as its manifest
/// lists them, and the manifest.
///
/// cost: one read of the manifest, and one copy per file.
fn copy_std(to: &Path) -> std::io::Result<()> {
    use hd_project::deps::stdlib::MANIFEST;
    let (root, manifest) = match std::env::var_os("HD_STD").map(std::path::PathBuf::from) {
        Some(root) => (root.clone(), root.join(MANIFEST)),
        None => (
            hd_driver::DEV_STD_ROOT.into(),
            hd_driver::DEV_STD_MANIFEST.into(),
        ),
    };
    let bytes = std::fs::read(manifest)?;
    let std = hd_project::std_bundle::decode_manifest(&bytes).map_err(std::io::Error::other)?;
    if std.hash != hd_driver::NATIVE_STD_HASH {
        return Err(std::io::Error::other("this std is not the one of `hd`"));
    }
    for file in std.files {
        let to = to.join(file.path);
        std::fs::create_dir_all(to.parent().unwrap_or(&to))?;
        std::fs::copy(root.join(file.path), to)?;
    }
    std::fs::write(to.join(MANIFEST), bytes)
}

/// Copies the folder `from` to `to`, which is not there yet.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("a folder") {
        let entry = entry.expect("an entry");
        let to = to.join(entry.file_name());
        if entry.file_type().expect("a type").is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("a copy");
        }
    }
}

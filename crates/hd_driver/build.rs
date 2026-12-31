//! Puts the native std source manifest and the browser source bundle beside the
//! build, and their identities in the compiler. Compiler binaries contain
//! identities and compiler-generated entry glue only.
//!
//! No stage runs in a build script, so it lexes nothing: the last release's
//! build of `selfhost/src/bin/std_files.hd` wrote both
//! (`scripts/build-stages.sh`), and `crates/hd_stages/build.rs` checks them
//! against the checkout and passes them here.

use hd_base::SliceSort as _;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hd_base::wire::Reader;
use hd_project::std_bundle;

/// Stops the build, which `what` keeps from making std.
fn stop(what: &str) -> ! {
    eprintln!("{what}");
    std::process::exit(1);
}

/// Checks that std's files below `root` are those of the manifest `bytes`: a
/// published package's `std/` can be changed after its manifest was made.
/// cost: one read and one hash of each file.
fn check_files(root: &Path, manifest: &std_bundle::Manifest<'_, std::ops::Range<usize>>) {
    assert!(!manifest.files.is_empty(), "a std of no files");
    for file in &manifest.files {
        let path = root.join(file.path);
        let text = std::fs::read(&path)
            .unwrap_or_else(|error| stop(&format!("cannot read std {}: {error}", path.display())));
        if hd_project::content_stamp(&text) != file.stamp {
            stop(&format!(
                "{} is not the file that std's manifest has",
                path.display()
            ));
        }
    }
}

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    // A published package cannot read outside its own directory, so
    // `tools/src/publish_crates.hd` copies `lib/std` into it as `std/` and
    // `target/stages/std.files` as `std.files`.
    let staged = Path::new(&manifest).join("std");
    let published = staged.is_dir();
    let made_path = if published {
        Path::new(&manifest).join("std.files")
    } else {
        Path::new(&manifest).join("../../target/stages/std.files")
    };
    println!("cargo::rerun-if-changed={}", made_path.display());
    let made = std::fs::read(&made_path).unwrap_or_else(|error| {
        stop(&format!(
            "cannot read std's manifest at `{}`: {error}\n\
             in a checkout, run: bash scripts/build-stages.sh",
            made_path.display()
        ))
    });
    let mut parts = Reader::new(&made);
    let [native_manifest, browser_bundle, entry_skim] = std::array::from_fn(|_| parts.blob());
    if !(parts.ok() && parts.at_end()) {
        stop("std's manifest and bundle are cut short");
    }
    let root = if published {
        staged
    } else {
        Path::new(&manifest).join("../../lib/std")
    };
    let root = hd_base::path::canonicalize(&root).unwrap_or(root);
    println!("cargo::rerun-if-changed={}", root.display());
    // The version of the `hd` this std is built with, which a compiler it
    // does not match names (`cli.command.std-version`).
    let native_manifest = std_bundle::with_version(native_manifest, env!("CARGO_PKG_VERSION"));
    let native = std_bundle::decode_manifest(&native_manifest)
        .unwrap_or_else(|error| stop(&format!("cannot read native std manifest: {error}")));
    check_files(&root, &native);
    let native_hash = native.hash;
    let browser_hash = std_bundle::decode(browser_bundle)
        .unwrap_or_else(|error| stop(&format!("cannot read browser std bundle: {error}")))
        .hash;
    // The hash of its file's text follows a skim's first part.
    let mut skim = Reader::new(entry_skim);
    skim.blob();
    let entry = skim.hash();
    if entry != hd_base::hash128(include_bytes!("src/rt_entry.hd")) {
        stop("rt_entry.hd is not the file whose skim this build has");
    }
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    let native_path = Path::new(&out).join("hd-std.manifest");
    let browser_path = Path::new(&out).join("hd-std.bundle");
    for (path, bytes) in [
        (&native_path, &native_manifest[..]),
        (&browser_path, browser_bundle),
        (&Path::new(&out).join("rt_entry.skim"), entry_skim),
    ] {
        std::fs::write(path, bytes).unwrap_or_else(|error| {
            eprintln!("cannot write std artifact {}: {error}", path.display());
            std::process::exit(1);
        });
    }
    let web =
        std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "wasm"));
    let std_hash = if web { browser_hash } else { native_hash };
    let mut entry_stamp = hd_base::StableHasher::new("source-content-stamp");
    entry_stamp.bytes(include_bytes!("src/rt_entry.hd"));
    let entry_stamp = entry_stamp.finish();
    let code = format!(
        "pub const STD_HASH: hd_base::Hash128 = hd_base::Hash128(u128::from_le_bytes({:?}));\n\
         pub const NATIVE_STD_HASH: hd_base::Hash128 = hd_base::Hash128(u128::from_le_bytes({:?}));\n\
         pub const BROWSER_STD_HASH: hd_base::Hash128 = hd_base::Hash128(u128::from_le_bytes({:?}));\n\
         pub const STD_ENTRY_STAMP: hd_base::Hash128 = hd_base::Hash128(u128::from_le_bytes({:?}));\n\
         pub const DEV_STD_ROOT: &str = {:?};\n\
         pub const DEV_STD_MANIFEST: &str = {:?};\n\
         pub const DEV_STD_BUNDLE: &str = {:?};\n",
        std_hash.0.to_le_bytes(),
        native_hash.0.to_le_bytes(),
        browser_hash.0.to_le_bytes(),
        entry_stamp.0.to_le_bytes(),
        root.to_string_lossy(),
        native_path.to_string_lossy(),
        browser_path.to_string_lossy(),
    );
    std::fs::write(Path::new(&out).join("std_manifest.rs"), code).unwrap_or_else(|error| {
        eprintln!("cannot write std identities: {error}");
        std::process::exit(1);
    });
    // crates/hd-lang/build.rs reads these as `DEP_HD_STD_*` and installs the
    // tree for `cargo install`, from a published package or a checkout alike.
    println!("cargo::metadata=root={}", root.display());
    println!("cargo::metadata=manifest={}", native_path.display());
    println!("cargo::metadata=hash={:032x}", native_hash.0);
    let [whole, runs] = if published {
        [published_build_id(); 2]
    } else {
        build_ids(&manifest)
    };
    println!("cargo::rustc-env=HD_BUILD_ID={whole:016x}");
    println!("cargo::rustc-env=HD_STAGES_BUILD_ID={runs:016x}");
}

/// FNV-1a: stable across toolchains and runs.
fn fnv(h: &mut u64, bytes: impl IntoIterator<Item = u8>) {
    for b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// The build ids of `crates/hd_cache/DESIGN.md` §5.3's `toolchain_key`: a hash of
/// Rust sources and manifests, the workspace's manifest and lockfile, which fix
/// every dependency's version and the profiles, and the build's configuration
/// ([`configuration`]), so an entry written by one compiler build never decodes
/// under another that may write other bytes. The first is of every crate, for
/// what the command keeps. The second is of this crate and of those it can
/// depend on ([`depends`]), which hold all the Rust that runs a stage and
/// serves it.
///
/// Neither has a crate's `tests` folder, which no compiler is built from.
fn build_ids(manifest: &str) -> [u64; 2] {
    let crates = Path::new(manifest).join("..");
    let crates = hd_base::path::canonicalize(&crates).unwrap_or(crates);
    println!("cargo::rerun-if-changed={}", crates.display());
    let mut h = FNV_START;
    let workspace = crates.join("..");
    for name in ["Cargo.toml", "Cargo.lock"] {
        let path = workspace.join(name);
        println!("cargo::rerun-if-changed={}", path.display());
        fnv(
            &mut h,
            name.bytes()
                .chain([0])
                .chain(std::fs::read(&path).unwrap_or_default()),
        );
    }
    // Entry glue is compiler code now held in an included HD source file.
    // Its changes must invalidate checked/link entries just as Rust changes do.
    fnv(&mut h, include_bytes!("src/rt_entry.hd").iter().copied());
    configuration(&mut h);
    let mut files = Vec::new();
    sources(&crates, &mut files);
    files.sort_stable();
    let runs_stages = depends(&crates, "hd_driver");
    let mut ids = [h; 2];
    for path in &files {
        let rel = path.strip_prefix(&crates).unwrap_or(path);
        let of_crate = rel.iter().next().unwrap_or_default().to_string_lossy();
        let text = std::fs::read(path).unwrap_or_default();
        let named = rel.to_string_lossy().into_owned();
        let [whole, stages] = &mut ids;
        for (id, holds) in [
            (whole, true),
            (stages, runs_stages.contains(of_crate.as_ref())),
        ] {
            if holds {
                fnv(id, named.bytes().chain([0]).chain(text.iter().copied()));
            }
        }
    }
    ids
}

/// The folder of the crate `name` and those of the crates below `crates` that
/// a build of it can depend on, with any features and for any target. A
/// development dependency is not one, nor what only a build script reads.
/// cost: one read of the manifest of each.
fn depends(crates: &Path, name: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::from([name.to_owned()]);
    let mut pending = vec![name.to_owned()];
    while let Some(name) = pending.pop() {
        let manifest = crates.join(&name).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest)
            .unwrap_or_else(|error| stop(&format!("cannot read {}: {error}", manifest.display())));
        let mut listed = false;
        for line in text.lines() {
            if let Some(table) = line.strip_prefix('[') {
                let table = table.trim_end().trim_end_matches(']');
                listed = table == "dependencies" || table.ends_with(".dependencies");
                // `[dependencies.NAME]` would be missed below.
                assert!(
                    !table.contains("dependencies."),
                    "{} has a table for one dependency",
                    manifest.display()
                );
                continue;
            }
            let key = line.split(['=', '.', ' ']).next().unwrap_or_default();
            // A crate's folder has its name.
            if listed && crates.join(key).join("Cargo.toml").is_file() && !key.is_empty() {
                assert!(
                    !line.contains("package"),
                    "{} renames {key}",
                    manifest.display()
                );
                if found.insert(key.to_owned()) {
                    pending.push(key.to_owned());
                }
            }
        }
    }
    found
}

/// What decides a compiler's bytes besides its sources, as rustc's
/// tracked options do: the features this crate is built with, which pick
/// code the backend emits (`checked-report`) and what tests
/// reach; whether debug assertions run, which add verifier passes; the
/// target the compiler runs on; and the rustc that compiled it. A build
/// that differs in any of them misses the other's entries.
/// Cost: one `rustc -vV` per run of this script.
fn configuration(h: &mut u64) {
    let mut features: Vec<String> = std::env::vars()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("CARGO_FEATURE_"))
        .collect();
    features.sort_stable();
    for name in &features {
        fnv(h, name.bytes().chain([0]));
    }
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    fnv(h, [u8::from(debug)]);
    let target = std::env::var("TARGET").unwrap_or_default();
    fnv(h, target.bytes().chain([0]));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = std::process::Command::new(rustc)
        .arg("-vV")
        .output()
        .map_or_else(|_| Vec::new(), |out| out.stdout);
    fnv(h, version);
}

/// A published package's build id: its version and the build's
/// configuration. The sibling directories of a package in cargo's registry
/// are every other crate on the machine, so the source hash of
/// [`build_ids`] has nothing to read there. The version names the same
/// thing, because the compiler crates require each other by exact version
/// (the root manifest's `[workspace.dependencies]`) and a published
/// version's sources never change. rustc keys its incremental cache the same
/// way, by the compiler's version string.
fn published_build_id() -> u64 {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut h = FNV_START;
    fnv(&mut h, b"published ".iter().copied().chain(version.bytes()));
    // Entry glue is compiler code, as in `build_ids`.
    fnv(&mut h, include_bytes!("src/rt_entry.hd").iter().copied());
    configuration(&mut h);
    h
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().is_none_or(|n| n != "tests") {
                    pending.push(p);
                }
            } else if p.extension().is_some_and(|x| x == "rs")
                || p.file_name().is_some_and(|n| n == "Cargo.toml")
            {
                out.push(p);
            }
        }
    }
}

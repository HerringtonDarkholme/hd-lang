//! Says where a checkout has the program `hd` and std, or where a published
//! package has them, and puts std's manifest beside the build, with its identity in
//! this crate.
//!
//! No program in hd runs in a build script: the last release's build of
//! `selfhost/src/bin/std_files.hd` wrote the manifest (`scripts/build-stages.sh`).
//! Nothing embeds a program either, so an edit of `selfhost/` reruns this only
//! when it changes that manifest.

use hd_base::SliceSort as _;
use std::path::{Path, PathBuf};

use hd_base::wire::Reader;

#[expect(dead_code, reason = "the crate reads a header by itself")]
#[path = "src/std_manifest.rs"]
mod std_manifest;

/// Stops the build, which `what` keeps from making std.
fn stop(what: &str) -> ! {
    eprintln!("{what}");
    std::process::exit(1);
}

/// Checks that std's files below `root` are those of the manifest `bytes`: a
/// published package's `std/` can be changed after its manifest was made.
/// cost: one read and one hash of each file.
fn check_files(root: &Path, manifest: &std_manifest::Manifest<'_, std::ops::Range<usize>>) {
    assert!(!manifest.files.is_empty(), "a std of no files");
    for file in &manifest.files {
        let path = root.join(file.path);
        let text = std::fs::read(&path)
            .unwrap_or_else(|error| stop(&format!("cannot read std {}: {error}", path.display())));
        if std_manifest::content_stamp(&text) != file.stamp {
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
    // The second is the texts that the playground's page fetches
    // (`tools/src/web_build.hd`).
    let [native_manifest, _] = std::array::from_fn(|_| parts.blob());
    if !(parts.ok() && parts.at_end()) {
        stop("std's files are cut short");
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
    let native_manifest = std_manifest::with_version(native_manifest, env!("CARGO_PKG_VERSION"));
    let native = std_manifest::decode_manifest(&native_manifest)
        .unwrap_or_else(|error| stop(&format!("cannot read native std manifest: {error}")));
    check_files(&root, &native);
    let native_hash = native.hash;
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    let native_path = Path::new(&out).join("hd-std.manifest");
    std::fs::write(&native_path, &native_manifest)
        .unwrap_or_else(|error| stop(&format!("cannot write {}: {error}", native_path.display())));
    let programs = programs(Path::new(&manifest), Path::new(&out));
    let code = format!(
        "/// The identity of the std that this `hd` is built with.\n\
         pub const STD_HASH: hd_base::Hash128 = hd_base::Hash128(u128::from_le_bytes({:?}));\n\
         pub const DEV_STD_ROOT: &str = {:?};\n\
         pub const DEV_STD_MANIFEST: &str = {:?};\n\
         /// Where a checkout has the programs that it built.\n\
         pub const DEV_PROGRAMS: Option<&str> = {programs:?};\n",
        native_hash.0.to_le_bytes(),
        root.to_string_lossy(),
        native_path.to_string_lossy(),
    );
    std::fs::write(Path::new(&out).join("places.rs"), code).unwrap_or_else(|error| {
        eprintln!("cannot write the places: {error}");
        std::process::exit(1);
    });
    // crates/hd-lang/build.rs reads these as `DEP_HD_PROGRAM_STD_*` and installs the
    // tree for `cargo install`, from a published package or a checkout alike.
    println!("cargo::metadata=std_root={}", root.display());
    println!("cargo::metadata=std_manifest={}", native_path.display());
    println!("cargo::metadata=std_hash={:032x}", native_hash.0);
    let id = if published {
        published_build_id()
    } else {
        build_id(&manifest)
    };
    println!("cargo::rustc-env=HD_BUILD_ID={id:016x}");
}

/// The folder of a checkout's programs; none in a published package, whose own this
/// puts beside the build and passes on as `DEP_HD_PROGRAM_DIR`. It has them in
/// `programs/`, but for the program `hd`, which crates.io takes only in parts, each
/// in a crate of its own (`tools/src/publish_crates.hd`).
fn programs(manifest: &Path, out: &Path) -> Option<String> {
    let staged = manifest.join("programs");
    if !staged.is_dir() {
        let root = manifest.parent().and_then(Path::parent)?;
        return Some(root.join("target/stages").to_string_lossy().into_owned());
    }
    println!("cargo::rerun-if-changed={}", staged.display());
    let dir = out.join("programs");
    let join = || {
        std::fs::create_dir_all(&dir)?;
        let mut hd = std::fs::File::create(dir.join("hd_native.wasm"))?;
        for part in (1..).map_while(|n| std::env::var_os(format!("DEP_HD_PROGRAM_{n}_PART"))) {
            std::io::copy(&mut std::fs::File::open(part)?, &mut hd)?;
        }
        for file in ["frames.wasm", "hd-stages.manifest"] {
            std::fs::copy(staged.join(file), dir.join(file))?;
        }
        Ok::<(), std::io::Error>(())
    };
    join().unwrap_or_else(|error| stop(&format!("cannot write {}: {error}", dir.display())));
    println!("cargo::metadata=dir={}", dir.display());
    None
}

/// FNV-1a: stable across toolchains and runs.
fn fnv(h: &mut u64, bytes: impl IntoIterator<Item = u8>) {
    for b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// The build id of a checkout: a hash of Rust sources and manifests, the
/// workspace's manifest and lockfile, which fix every dependency's version and the
/// profiles, and the build's configuration ([`configuration`]), so an entry of the
/// cache that one build of `hd` wrote is never read by another that may write
/// other bytes. A crate's `tests` folder is not in it: no `hd` is built from that.
fn build_id(manifest: &str) -> u64 {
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
    configuration(&mut h);
    let mut files = Vec::new();
    sources(&crates, &mut files);
    files.sort_stable();
    for path in &files {
        let rel = path.strip_prefix(&crates).unwrap_or(path);
        let text = std::fs::read(path).unwrap_or_default();
        let named = rel.to_string_lossy().into_owned();
        fnv(&mut h, named.bytes().chain([0]).chain(text));
    }
    h
}

/// What decides a compiler's bytes besides its sources, as rustc's
/// tracked options do: the features this crate is built with, which pick
/// what tests reach; whether debug assertions run, which add verifier passes; the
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
/// [`build_id`] has nothing to read there. The version names the same
/// thing, because the compiler crates require each other by exact version
/// (the root manifest's `[workspace.dependencies]`) and a published
/// version's sources never change. rustc keys its incremental cache the same
/// way, by the compiler's version string.
fn published_build_id() -> u64 {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut h = FNV_START;
    fnv(&mut h, b"published ".iter().copied().chain(version.bytes()));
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

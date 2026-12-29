//! Builds the vendored QBE as a library (`vendor/qbe/README.md`) for every
//! target listed in `targets`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(engine_supported)");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let targets = manifest.join("targets");
    println!("cargo::rerun-if-changed={}", targets.display());
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let key = format!("{arch}-{os}");
    let list = std::fs::read_to_string(&targets).expect("crates/hd_engine/targets is readable");
    let supported = list
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .any(|l| l == key);
    if !supported {
        return;
    }
    println!("cargo::rustc-cfg=engine_supported");

    let deftgt = match (arch.as_str(), os.as_str()) {
        ("x86_64", "linux") => "T_amd64_sysv",
        ("x86_64", "windows") => "T_amd64_win",
        ("aarch64", "macos") => "T_arm64_apple",
        ("aarch64", "linux") => "T_arm64",
        _ => panic!("no QBE default target mapped for {key}"),
    };

    let qbe = manifest.join("../../vendor/qbe");
    println!("cargo::rerun-if-changed={}", qbe.display());
    let mut build = cc::Build::new();
    // QBE compiles cleanly under GCC, Clang, clang-cl, and MSVC `/std:c11`
    // (TLS via `__declspec(thread)`, atomics by intrinsics when not clang,
    // hoisted file-scope matcher arrays).
    build
        .std("c11")
        .warnings(false)
        // QBE is most of a compile, so it is fast in a debug build too.
        .opt_level(2)
        .include(&qbe)
        .define("Deftgt", deftgt);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.define("_CRT_SECURE_NO_WARNINGS", None);
    }
    if std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_none() {
        build.define("NDEBUG", None);
    }
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    // The Makefile's `config.h` names the default target, which the engine
    // always passes.
    std::fs::write(Path::new(&out).join("config.h"), "").expect("OUT_DIR is writable");
    build.include(&out);
    let mut code = Vec::new();
    for part in ["", "amd64", "arm64", "rv64"] {
        // Without the command and its ELF writer.
        let files = files(&qbe.join(part), &["c"]).into_iter();
        code.extend(files.filter(|path| !path.ends_with("main.c") && !path.ends_with("elf.c")));
    }
    if build.clone().files(&code).try_compile("qbe").is_err() {
        // That stopped at the first file with an error. Show those of each.
        let bad = |path: &&PathBuf| {
            let mut one = build.clone();
            one.file(path).try_compile_intermediates().is_err()
        };
        let bad: Vec<_> = code.iter().filter(bad).collect();
        panic!("QBE does not compile: {bad:?}");
    }
    // The stage that makes QBE's input, with that of itself. This crate is not
    // published, so it is always built in a checkout.
    let made = manifest.join("../../target/stages/qbe.files");
    println!("cargo::rerun-if-changed={}", made.display());
    assert!(
        made.is_file(),
        "{} is missing; run: bash scripts/build-stages.sh",
        made.display()
    );
    println!("cargo::rustc-env=HD_QBE_FILES={}", made.display());
    println!(
        "cargo::rustc-env=HD_ENGINE_SOURCES={:016x}",
        sources(&qbe, &made)
    );
}

/// What code depends on: the sources of QBE and of this crate, and the stage
/// that makes QBE's input. An image has their hash, so no other engine loads
/// it.
fn sources(qbe: &Path, stage: &Path) -> u64 {
    use std::hash::Hasher as _;
    let mut hash = std::hash::DefaultHasher::new();
    hash.write(&std::fs::read(stage).expect("the stage's files"));
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    println!("cargo::rerun-if-changed={}", own.display());
    let parts = [
        qbe.to_path_buf(),
        qbe.join("amd64"),
        qbe.join("arm64"),
        own.join("compile"),
        own.join("arch"),
        own.join("os"),
        own,
    ];
    for part in parts {
        if !part.is_dir() {
            continue;
        }
        for file in files(&part, &["c", "h", "rs"]) {
            hash.write(&std::fs::read(file).expect("a readable source"));
        }
    }
    hash.finish()
}

/// The files of `folder` with one of the `extensions`, by name.
fn files(folder: &Path, extensions: &[&str]) -> BTreeSet<PathBuf> {
    let entries = std::fs::read_dir(folder).expect("the sources are in the repository");
    entries
        .map(|entry| entry.expect("a readable directory").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| extensions.iter().any(|e| ext == *e))
        })
        .collect()
}

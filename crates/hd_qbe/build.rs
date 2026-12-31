//! Builds the vendored QBE as a library (`vendor/qbe/README.md`) for the
//! systems that hd's engine runs on. It reads QBE alone, so an edit of the
//! engine or of a compiler stage compiles no C.
//!
//! cost: after a change below `vendor/qbe`, all of QBE, on as many cores as
//! cargo's jobserver gives.

use std::collections::BTreeSet;
use std::hash::Hasher as _;
use std::path::{Path, PathBuf};

/// The folders of QBE that are built, below its own.
const PARTS: [&str; 4] = ["", "amd64", "arm64", "rv64"];

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // The systems that the engine runs on, with QBE's name of each.
    let deftgt = match (arch.as_str(), os.as_str()) {
        ("x86_64", "linux") => "T_amd64_sysv",
        ("x86_64", "windows") => "T_amd64_win",
        ("aarch64", "macos") => "T_arm64_apple",
        ("aarch64", "linux") => "T_arm64",
        _ => {
            println!(
                "cargo::error=hd's engine makes no code for {arch} {os}; build hd without its feature `native`, to run programs on Node"
            );
            return;
        }
    };

    // A published package holds QBE's sources (`tools/src/publish_crates.hd`);
    // a checkout has them outside of this crate.
    let own = manifest.join("qbe");
    let qbe = if own.exists() {
        own
    } else {
        manifest.join("../../vendor/qbe")
    };
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={}", qbe.display());
    let mut build = cc::Build::new();
    // QBE compiles cleanly under GCC, Clang, clang-cl, and MSVC `/std:c11`
    // (TLS via `__declspec(thread)`, `<intrin.h>` atomics when not clang,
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
    for part in PARTS {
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
    println!("cargo::rustc-env=HD_QBE_SOURCES={:016x}", sources(&qbe));
}

/// The hash of QBE's sources (`SOURCES` in `src/lib.rs`).
fn sources(qbe: &Path) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    for file in PARTS
        .iter()
        .flat_map(|part| files(&qbe.join(part), &["c", "h"]))
    {
        hash.write(&std::fs::read(file).expect("a readable source"));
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

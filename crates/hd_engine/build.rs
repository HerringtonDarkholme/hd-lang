//! Builds the vendored QBE as a library (`vendor/qbe/README.md`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn main() {
    // `src/lib.rs` is empty for any other target.
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if !(is("CARGO_CFG_TARGET_ARCH", "x86_64") && is("CARGO_CFG_TARGET_OS", "linux")) {
        return;
    }
    let qbe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/qbe");
    println!("cargo::rerun-if-changed={}", qbe.display());
    let mut build = cc::Build::new();
    build
        .std("c11")
        .warnings(false)
        // QBE is most of a compile, so it is fast in a debug build too.
        .opt_level(2)
        .include(&qbe)
        .define("Deftgt", "T_amd64_sysv");
    if std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_none() {
        build.define("NDEBUG", None);
    }
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    // The Makefile's `config.h` names the default target, which the engine
    // always passes.
    std::fs::write(Path::new(&out).join("config.h"), "").expect("OUT_DIR is writable");
    build.include(&out);
    for part in ["", "amd64", "arm64", "rv64"] {
        // Without the command and its ELF writer.
        let files = files(&qbe.join(part), &["c"]).into_iter();
        build.files(files.filter(|path| !path.ends_with("main.c") && !path.ends_with("elf.c")));
    }
    build.compile("qbe");
    // The stage that makes QBE's input, with that of itself. This crate is not
    // published, so it is always built in a checkout.
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/stages/qbe.files");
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
        own.join("compile"),
        own,
    ];
    for part in parts {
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

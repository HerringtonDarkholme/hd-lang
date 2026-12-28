//! Builds the vendored QBE as a library (`vendor/qbe/README.md`).

use std::path::Path;

fn main() {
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
        let entries = std::fs::read_dir(qbe.join(part)).expect("the sources are in the repository");
        let mut files: Vec<_> = entries
            .map(|entry| entry.expect("a readable directory").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "c"))
            // The command and its ELF writer.
            .filter(|path| !path.ends_with("main.c") && !path.ends_with("elf.c"))
            .collect();
        files.sort();
        build.files(files);
    }
    build.compile("qbe");
    // The stage that makes QBE's input, with that of itself.
    let files = std::env::var("DEP_HD_STAGES_QBE_FILES").expect("hd_stages names its files");
    println!("cargo::rerun-if-changed={files}\ncargo::rustc-env=HD_QBE_FILES={files}");
    println!("cargo::rustc-env=HD_ENGINE_SOURCES={:016x}", sources(&qbe, Path::new(&files)));
}

/// What code depends on: the sources of QBE and of this crate, and the stage
/// that makes QBE's input, which an image
/// names so that no other engine loads it.
fn sources(qbe: &Path, stage: &Path) -> u64 {
    use std::hash::Hasher as _;
    let mut hash = std::hash::DefaultHasher::new();
    hash.write(&std::fs::read(stage).expect("the stage's files"));
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    println!("cargo::rerun-if-changed={}", own.display());
    let parts = [qbe.to_path_buf(), qbe.join("amd64"), own.join("compile"), own];
    for part in parts {
        let entries = std::fs::read_dir(part).expect("the sources are in the repository");
        let mut files: Vec<_> = entries
            .map(|entry| entry.expect("a readable directory").path())
            .filter(|path| path.extension().is_some_and(|ext| ["c", "h", "rs"].iter().any(|e| ext == *e)))
            .collect();
        files.sort();
        for file in files {
            hash.write(&std::fs::read(file).expect("a readable source"));
        }
    }
    hash.finish()
}

//! Builds the vendored QBE as a library (`vendor/qbe/README.md`) for the
//! systems that the engine runs on, and the calls of the system's TLS
//! (`src/os/tls/tls.h`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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

    // macOS has TLS by rustls (`src/os/tls/rustls.rs`), and a static executable of musl has
    // none, as it can open no library.
    let musl = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("musl");
    let features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    let fixed = musl && features.split(',').any(|feature| feature == "crt-static");
    let rustls = os == "macos" || std::env::var_os("CARGO_FEATURE_TLS_RUSTLS").is_some();
    if !fixed && !rustls {
        // It opens the library itself at its first use, so nothing is linked here.
        let mut tls = cc::Build::new();
        tls.std("c11")
            .define("_GNU_SOURCE", None)
            .opt_level(2)
            .file(manifest.join(format!("src/os/tls/{os}.c")));
        if musl {
            // A distribution's GCC turns this on, and glibc's headers then call checked
            // functions that musl has not.
            tls.flag("-U_FORTIFY_SOURCE");
        }
        tls.compile("hd_tls");
    }

    // A published package holds QBE's sources and the program that makes images
    // (`tools/src/publish_crates.hd`); a checkout has them outside of
    // this crate.
    let held = |name: &str, checkout: &str| {
        let own = manifest.join(name);
        let path = if own.exists() {
            own
        } else {
            manifest.join(checkout)
        };
        println!("cargo::rerun-if-changed={}", path.display());
        path
    };
    let qbe = held("qbe", "../../vendor/qbe");
    let mut shim = cc::Build::new();
    shim.std("c11").file("src/os/trap.c");
    shim.compile("hd_trap");
    if std::env::var_os("CARGO_FEATURE_COMPILER").is_some() {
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
        if std::env::var_os("CARGO_FEATURE_TESTING").is_some() {
            build.define("QBE_COUNT_WORK", None);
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
        let mut hash = cc::Build::new();
        hash.std("c11").opt_level(2).file("src/os/sha256.c");
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
            // Without these the compiler has no names for the instructions. The file asks the
            // processor before it takes one.
            hash.flag_if_supported("-march=armv8-a+crypto");
        }
        hash.compile("hd_sha256");
    }
    // The program that makes images, as the input of QBE that it has of itself.
    let made = held("image.files", "../../target/stages/image.files");
    assert!(
        made.is_file(),
        "{} is missing; run: bash scripts/build-stages.sh",
        made.display()
    );
    println!("cargo::rustc-env=HD_IMAGE_FILES={}", made.display());
    println!(
        "cargo::rustc-env=HD_ENGINE_SOURCES={:016x}",
        sources(&qbe, &made)
    );
}

/// What code depends on: the sources of QBE and of this crate, and the program
/// that makes images. An image has their hash, so no other engine loads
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

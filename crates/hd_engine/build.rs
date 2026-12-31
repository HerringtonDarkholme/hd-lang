//! Builds the vendored QBE as a library (`vendor/qbe/README.md`) for the
//! systems that the engine runs on.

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

    // A published package holds QBE's sources and the stage that makes its
    // input (`tools/src/publish_crates.hd`); a checkout has them outside of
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
    // `hd` that counts its work (`HD_WORK`) for the scale check.
    println!("cargo::rustc-check-cfg=cfg(counts_qbe)");
    if std::env::var_os("CARGO_FEATURE_COUNT_QBE").is_some()
        && os == "linux"
        && std::env::var("HOST") == std::env::var("TARGET")
    {
        counted(&build, &code, manifest, Path::new(&out));
        let words = held("qbe-counted.files", "../../target/stages/qbe-counted.files");
        assert!(
            words.is_file(),
            "{} is missing; run: bash scripts/build-stages.sh",
            words.display()
        );
        println!("cargo::rustc-env=HD_QBE_COUNTED={}", words.display());
        println!("cargo::rustc-cfg=counts_qbe");
    }
    // The stage that makes QBE's input, with that of itself.
    let made = held("qbe.files", "../../target/stages/qbe.files");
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

/// Builds QBE a second time, as `libqbe_counted.a`, whose code counts the
/// blocks that it runs (`src/compile/count.c`). The two copies have the same
/// names, so this one is linked into one object, of which only the names that
/// start with `qbe_counted` are left.
///
/// cost: about as long as the first copy takes.
fn counted(build: &cc::Build, code: &[PathBuf], manifest: &Path, out: &Path) {
    let own = manifest.join("src/compile/count.c");
    println!("cargo::rerun-if-changed={}", own.display());
    let folder = out.join("counted");
    std::fs::create_dir_all(&folder).expect("OUT_DIR is writable");
    let mut plain = build.clone();
    // The C library's headers have bodies for some names, which call it past
    // the ones that count.
    plain.out_dir(&folder).flag("-U_FORTIFY_SOURCE");
    let mut traced = plain.clone();
    traced.flag("-fsanitize-coverage=trace-pc");
    for name in [
        "calloc",
        "memcmp",
        "memcpy",
        "memmove",
        "memset",
        "realloc",
        // Those that the engine calls.
        "qbe_compile_words",
        "qbe_done",
        "qbe_error",
    ] {
        let to = format!("qbe_counted_{}", name.trim_start_matches("qbe_"));
        traced.define(name, to.as_str());
    }
    let mut objects = traced.files(code).compile_intermediates();
    objects.extend(plain.file(&own).compile_intermediates());
    let whole = folder.join("whole.o");
    let run = |command: &mut std::process::Command| {
        let status = command.status();
        assert!(
            status.is_ok_and(|status| status.success()),
            "cannot link the QBE that counts: {command:?}"
        );
    };
    let compiler = plain.get_compiler();
    run(std::process::Command::new(compiler.path())
        .args(["-r", "-nostdlib", "-o"])
        .arg(&whole)
        .args(&objects));
    let objcopy = std::env::var_os("OBJCOPY").unwrap_or_else(|| "objcopy".into());
    run(std::process::Command::new(objcopy)
        .args(["--wildcard", "--keep-global-symbol=qbe_counted*"])
        .arg(&whole));
    cc::Build::new()
        .object(&whole)
        .out_dir(&folder)
        .compile("qbe_counted");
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

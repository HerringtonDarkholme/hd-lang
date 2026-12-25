//! Writes the native std source manifest and browser source bundle.
//! Compiler binaries contain identities and compiler-generated entry glue only.
//!
//! No stage runs in a build script, so it lexes nothing: the tokens and the
//! skeleton of each source are those the last release's build of the lexer
//! wrote (`scripts/build-stages.sh`), which `crates/hd_stages/build.rs`
//! checks against the checkout and passes here.

use hd_base::SliceSort as _;
use std::path::{Path, PathBuf};

use hd_project::file_skim::FileSkim;
use hd_project::std_bundle;
use hd_syntax::columns::{LexedFile, read_files};
#[path = "src/strip_comments.rs"]
mod strip_comments;

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        let entries =
            std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        for entry in entries {
            let p = entry.map_err(|error| error.to_string())?.path();
            if p.is_dir() {
                pending.push(p);
            } else if p.extension().is_some_and(|x| x == "hd") {
                let rel = p.strip_prefix(root).map_err(|error| error.to_string())?;
                out.push((rel.to_string_lossy().replace('\\', "/"), p));
            }
        }
    }
    Ok(())
}

/// The files std's documentation includes (`cli.doc.include.std`), each
/// read once, by its path below `root`. A source's include that leaves the
/// std root, also through a symbolic link, or names no readable UTF-8
/// file stops the build, so every installed std resolves its includes.
/// An included `.hd` source is already in the manifest.
/// cost: one pass over the comments of each source that holds `@include(`,
/// and one read per distinct included file.
fn included_documents(
    root: &Path,
    sources: &[(&str, String)],
    lexed: &Lexed<'_>,
) -> Vec<(String, String)> {
    let mut found = std::collections::BTreeMap::new();
    for (rel, text) in sources {
        if !text.contains("@include(") {
            continue;
        }
        for include in hd_project::doc_includes(text, &lexed.std(rel, text).lexed) {
            let at = (*rel, include.line + 1, include.path);
            let clean = hd_project::doc_include_relative(include.path, "std")
                .unwrap_or_else(|error| refuse(at, &error));
            let path = clean.to_string_lossy().replace('\\', "/");
            if sources.iter().any(|(source, _)| *source == path) || found.contains_key(&path) {
                continue;
            }
            let real = hd_base::path::canonicalize(root.join(&clean))
                .unwrap_or_else(|error| refuse(at, &error.to_string()));
            if !real.starts_with(root) {
                refuse(
                    at,
                    "the include path leaves the std root through a symbolic link",
                );
            }
            let text = std::fs::read_to_string(&real)
                .unwrap_or_else(|error| refuse(at, &error.to_string()));
            found.insert(path, text);
        }
    }
    found.into_iter().collect()
}

/// The source files as the last release's build of the lexer read them, by
/// their paths in the checkout.
struct Lexed<'a>(std::collections::BTreeMap<&'a str, LexedFile<'a>>);

impl Lexed<'_> {
    /// The one at `path`, whose text is `text`. One of another text stops
    /// the build: `std/` of a package that was changed after it was made.
    fn of(&self, path: &str, text: &str) -> &LexedFile<'_> {
        let hash = hd_base::hash128(text.as_bytes());
        let found = self.0.get(path);
        found
            .filter(|file| file.skeleton.source_hash == hash)
            .unwrap_or_else(|| {
                eprintln!("{path} is not the file whose tokens this build has");
                std::process::exit(1);
            })
    }

    /// The std source at `rel` below its root.
    fn std(&self, rel: &str, text: &str) -> &LexedFile<'_> {
        self.of(&format!("lib/std/{rel}"), text)
    }
}

/// The skim of `text`, the source `file`.
fn skim(text: &str, file: &LexedFile<'_>) -> FileSkim {
    FileSkim::of_syntax(text, &file.lexed, file.skeleton.clone())
}

fn refuse((rel, line, path): (&str, usize, &str), error: &str) -> ! {
    eprintln!("lib/std/{rel}:{line}: cannot include `{path}`: {error}");
    std::process::exit(1);
}

fn main() {
    // Which hd_stages's build script gives, as the package it links.
    let columns = std::env::var("DEP_HD_STAGES_STD_COLUMNS").unwrap_or_default();
    println!("cargo::rerun-if-changed={columns}");
    let columns = std::fs::read(&columns).unwrap_or_else(|error| {
        eprintln!("cannot read std's tokens at `{columns}`: {error}");
        std::process::exit(1);
    });
    let lexed = read_files(&columns).unwrap_or_else(|error| {
        eprintln!("cannot read std's tokens: {error}");
        std::process::exit(1);
    });
    let lexed = Lexed(lexed.into_iter().map(|file| (file.path, file)).collect());
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    // A published package cannot read outside its own directory, so
    // `tools/src/publish_crates.hd` copies `lib/std` into it as `std/`. That
    // copy is also what tells a package from a checkout: the script stages
    // outside the source tree, so a checkout never has one.
    let staged = Path::new(&manifest).join("std");
    let published = staged.is_dir();
    let root = if published {
        staged
    } else {
        Path::new(&manifest).join("../../lib/std")
    };
    let root = hd_base::path::canonicalize(&root).unwrap_or(root);
    println!("cargo::rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    walk(&root, &root, &mut files).unwrap_or_else(|error| {
        eprintln!("cannot discover std source tree: {error}");
        std::process::exit(1);
    });
    assert!(
        !files.is_empty(),
        "no std sources under {}: build the compiler from its complete source checkout",
        root.display()
    );
    files.sort_stable();
    let out = std::env::var("OUT_DIR").unwrap_or_default();
    // One walk, one read and one skim per source. Native compiles the
    // distributed raw tree; only the browser bundle strips comments, tests
    // and native lines.
    let mut native_files = Vec::new();
    let mut browser_files = Vec::new();
    let mut skims = Vec::new();
    for (rel, abs) in &files {
        let text = std::fs::read_to_string(abs).unwrap_or_else(|error| {
            eprintln!("cannot read std {}: {error}", abs.display());
            std::process::exit(1);
        });
        let file = lexed.std(rel, &text);
        skims.push(skim(&text, file));
        if !matches!(
            rel.as_str(),
            "rt/checked/mod.hd" | "rt/checked_report/mod.hd"
        ) {
            let browser = strip_comments::strip_browser_source(&text, &file.lexed, &file.skeleton)
                .unwrap_or_else(|errors| {
                    eprintln!("cannot bundle browser std {rel}: {errors:?}");
                    std::process::exit(1);
                });
            browser_files.push((rel.as_str(), browser));
        }
        native_files.push((rel.as_str(), text));
    }
    let documents = included_documents(&root, &native_files, &lexed);
    let mut native_refs: Vec<_> = native_files
        .iter()
        .zip(&skims)
        .map(|((p, t), skim)| (*p, t.as_str(), Some(skim)))
        .chain(
            documents
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_str(), None)),
        )
        .collect();
    native_refs.sort_stable_by(|a, b| a.0.cmp(b.0));
    let browser_refs: Vec<_> = browser_files
        .iter()
        .map(|(p, t)| (*p, t.as_str()))
        .collect();
    // The version of the `hd` this std is built with, which a compiler it
    // does not match names (`cli.command.std-version`).
    let version = env!("CARGO_PKG_VERSION");
    let native_manifest =
        std_bundle::encode_manifest(&native_refs, version).unwrap_or_else(|error| {
            eprintln!("cannot encode native std manifest: {error}");
            std::process::exit(1);
        });
    let browser_bundle = std_bundle::encode(&browser_refs).unwrap_or_else(|error| {
        eprintln!("cannot encode browser std bundle: {error}");
        std::process::exit(1);
    });
    let native = std_bundle::decode_manifest(&native_manifest).unwrap_or_else(|error| {
        eprintln!("cannot read native std manifest: {error}");
        std::process::exit(1);
    });
    // A compiler decodes a skim only when a check needs it, so the build
    // decodes every one before the manifest can be distributed.
    for file in &native.files {
        if std_bundle::kind_of(&file.metadata) == std_bundle::Kind::Document {
            continue;
        }
        if let Err(error) = std_bundle::decode_skim(&native_manifest[file.metadata.clone()]) {
            eprintln!(
                "cannot read native std manifest skim of {}: {error}",
                file.path
            );
            std::process::exit(1);
        }
    }
    let native_hash = native.hash;
    // The bundle shares the header framing; decoding here also checks the
    // writer's byte ranges before either sidecar can be distributed.
    let browser_hash = std_bundle::decode(&browser_bundle)
        .unwrap_or_else(|error| {
            eprintln!("cannot read browser std bundle: {error}");
            std::process::exit(1);
        })
        .hash;
    let mut entry_skim = hd_base::wire::Writer::default();
    let entry = include_str!("src/rt_entry.hd");
    let entry_file = lexed.of("crates/hd_driver/src/rt_entry.hd", entry);
    skim(entry, entry_file).write(&mut entry_skim);
    std_bundle::decode_skim(&entry_skim.bytes).unwrap_or_else(|error| {
        eprintln!("cannot read the skim of rt_entry.hd: {error}");
        std::process::exit(1);
    });
    let native_path = Path::new(&out).join("hd-std.manifest");
    let browser_path = Path::new(&out).join("hd-std.bundle");
    for (path, bytes) in [
        (&native_path, native_manifest),
        (&browser_path, browser_bundle),
        (&Path::new(&out).join("rt_entry.skim"), entry_skim.bytes),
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
    let id = if published {
        published_build_id()
    } else {
        build_id(&manifest)
    };
    println!("cargo::rustc-env=HD_BUILD_ID={id:016x}");
}

/// FNV-1a: stable across toolchains and runs.
fn fnv(h: &mut u64, bytes: impl IntoIterator<Item = u8>) {
    for b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// The compiler build id of `crates/hd_cache/DESIGN.md` §5.3's `toolchain_key`: a hash of every
/// compiler crate's Rust sources and manifests, the workspace's manifest and
/// lockfile, which fix every dependency's version and the profiles, and the
/// build's configuration ([`configuration`]), so an entry written by one
/// compiler build never decodes under another that may write other bytes.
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
    let mut files = Vec::new();
    sources(&crates, &mut files);
    files.sort_stable();
    for path in &files {
        let rel = path
            .strip_prefix(&crates)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        fnv(
            &mut h,
            rel.bytes()
                .chain([0])
                .chain(std::fs::read(path).unwrap_or_default()),
        );
    }
    // Entry glue is compiler code now held in an included HD source file.
    // Its changes must invalidate checked/link entries just as Rust changes do.
    fnv(&mut h, include_bytes!("src/rt_entry.hd").iter().copied());
    configuration(&mut h);
    h
}

/// What decides a compiler's bytes besides its sources, as rustc's
/// tracked options do: the features this crate is built with, which pick
/// code the backend emits (`checked-report`, `ledger`) and what tests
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
/// [`build_id`] has nothing to read there. The version names the same
/// thing, because the compiler crates require each other by exact version
/// (the root manifest's `[workspace.dependencies]`) and a published
/// version's sources never change. rustc keys its incremental cache the same
/// way, by the compiler's version string.
fn published_build_id() -> u64 {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut h = FNV_START;
    fnv(&mut h, b"published ".iter().copied().chain(version.bytes()));
    // Entry glue is compiler code, as in `build_id`.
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
                pending.push(p);
            } else if p.extension().is_some_and(|x| x == "rs")
                || p.file_name().is_some_and(|n| n == "Cargo.toml")
            {
                out.push(p);
            }
        }
    }
}

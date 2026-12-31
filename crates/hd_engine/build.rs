//! Hashes what the engine's code depends on. QBE is a crate of its own,
//! `hd_qbe`, so an edit here or of a compiler stage compiles no C.

use std::collections::BTreeSet;
use std::hash::Hasher as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    println!("cargo::rerun-if-changed=build.rs");
    // The stage that makes QBE's input, with that of itself. A published
    // package holds it (`tools/src/publish_crates.hd`).
    let own = manifest.join("qbe.files");
    let made = if own.exists() {
        own
    } else {
        manifest.join("../../target/stages/qbe.files")
    };
    println!("cargo::rerun-if-changed={}", made.display());
    assert!(
        made.is_file(),
        "{} is missing; run: bash scripts/build-stages.sh",
        made.display()
    );
    println!("cargo::rustc-env=HD_QBE_FILES={}", made.display());
    println!("cargo::rustc-env=HD_ENGINE_SOURCES={:016x}", sources(&made));
}

/// What code depends on beside QBE (`hd_qbe::SOURCES`): the sources of this
/// crate, and the stage that makes QBE's input. An image has their hash, so no
/// other engine loads it.
fn sources(stage: &Path) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    hash.write(&std::fs::read(stage).expect("the stage's files"));
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    println!("cargo::rerun-if-changed={}", own.display());
    for part in [own.join("compile"), own.join("arch"), own.join("os"), own] {
        let entries = std::fs::read_dir(part).expect("the sources are in the repository");
        let files: BTreeSet<PathBuf> = entries
            .map(|entry| entry.expect("a readable directory").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
            .collect();
        for file in files {
            hash.write(&std::fs::read(file).expect("a readable source"));
        }
    }
    hash.finish()
}

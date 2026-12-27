//! Says where a published package holds its modules, as
//! `DEP_HD_STAGES_CODE_DIR`.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let staged = manifest.join("stages");
    println!("cargo::rerun-if-changed=build.rs");
    if staged.is_dir() {
        println!("cargo::rerun-if-changed={}", staged.display());
        println!("cargo::metadata=dir={}", staged.display());
    }
}

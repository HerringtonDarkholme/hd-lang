//! Names the target for `node.rs`, and says if hd's own engine is there.

use std::path::Path;

fn main() {
    // The target triple whose `native/<target-triple>/` folder a C provider's
    // library is found in (`cli.host.c.file`).
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    // Whether hd's own engine is there (`src/engine.rs`).
    println!("cargo::rustc-check-cfg=cfg(native_engine)");
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_NATIVE").is_none() {
        return;
    }
    let targets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hd_engine/targets");
    if !targets.is_file() {
        return;
    }
    println!("cargo::rerun-if-changed={}", targets.display());
    let target = |key: &str| std::env::var(key).unwrap_or_default();
    let key = format!(
        "{}-{}",
        target("CARGO_CFG_TARGET_ARCH"),
        target("CARGO_CFG_TARGET_OS")
    );
    let list = std::fs::read_to_string(&targets).expect("crates/hd_engine/targets is readable");
    if list
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .any(|l| l == key)
    {
        println!("cargo::rustc-cfg=native_engine");
    }
}

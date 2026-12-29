//! Names the target for `precompiled.rs`. `crates/hd_run_native` has this
//! script too, and is empty where hd's own engine does not run, so that a build of the
//! whole workspace passes on every system.

use std::path::Path;

fn main() {
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    println!("cargo::rerun-if-env-changed=TARGET");
    println!("cargo::rustc-check-cfg=cfg(no_engine, own_engine)");
    let var = |key: &str| std::env::var(key).unwrap_or_default();
    if var("CARGO_PKG_NAME") != "hd_run_native" {
        return;
    }
    println!("cargo::rustc-cfg=own_engine");
    let targets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hd_engine/targets");
    println!("cargo::rerun-if-changed={}", targets.display());
    let key = format!(
        "{}-{}",
        var("CARGO_CFG_TARGET_ARCH"),
        var("CARGO_CFG_TARGET_OS")
    );
    let list = std::fs::read_to_string(&targets).expect("crates/hd_engine/targets is readable");
    let has = list
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .any(|l| l == key);
    if !has {
        println!("cargo::rustc-cfg=no_engine");
    }
}

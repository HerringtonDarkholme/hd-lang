//! Names the target for `precompiled.rs`. `crates/hd_run_native` has this
//! script too, and is empty where hd's own engine does not run, so that a build of the
//! whole workspace passes on every system.

fn main() {
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    println!("cargo::rerun-if-env-changed=TARGET");
    println!("cargo::rustc-check-cfg=cfg(no_engine)");
    let var = |key: &str| std::env::var(key).unwrap_or_default();
    let has = var("CARGO_CFG_TARGET_ARCH") == "x86_64" && var("CARGO_CFG_TARGET_OS") == "linux";
    if var("CARGO_PKG_NAME") == "hd_run_native" && !has {
        println!("cargo::rustc-cfg=no_engine");
    }
}

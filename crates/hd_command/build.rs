//! Names the target for `node.rs`, and says if hd's own engine is there.

fn main() {
    // The target triple whose `native/<target-triple>/` folder a C provider's
    // library is found in (`cli.host.c.file`).
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    // Whether hd's own engine is there (`src/engine.rs`).
    println!("cargo::rustc-check-cfg=cfg(native_engine)");
    let target = |key: &str| std::env::var(key).unwrap_or_default();
    if std::env::var_os("CARGO_FEATURE_NATIVE").is_some()
        && target("CARGO_CFG_TARGET_ARCH") == "x86_64"
        && target("CARGO_CFG_TARGET_OS") == "linux"
    {
        println!("cargo::rustc-cfg=native_engine");
    }
    println!("cargo::rerun-if-changed=build.rs");
}

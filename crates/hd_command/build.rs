//! Names the target for `node.rs`.

fn main() {
    // The target triple whose `native/<target-triple>/` folder a C provider's
    // library is found in (`cli.host.c.file`).
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-offline=-Wl,-headerpad,0x100");
    }
}

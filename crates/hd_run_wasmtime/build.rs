//! Names the target for `precompiled.rs`.

fn main() {
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    println!("cargo::rerun-if-env-changed=TARGET");
}

//! Reserves Mach-O load-command header padding in `hd-runtime` on macOS so
//! `hd_host::standalone::package` always has room to insert the 72-byte `__HD`
//! `LC_SEGMENT_64` load command without shifting `__TEXT` sections.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime-min=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-min-offline=-Wl,-headerpad,0x100");
    }
}

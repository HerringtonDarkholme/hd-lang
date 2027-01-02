//! How the runtime stubs are linked.
//!
//! Reserves Mach-O load-command header padding in `hd-runtime` on macOS so
//! `selfhost/src/native/macho.hd` always has room to insert the 72-byte `__HD`
//! `LC_SEGMENT_64` load command without shifting `__TEXT` sections.
//!
//! Puts the functions that a program's start runs next to each other in the
//! static runtime of Linux (`src/bin/static_runtime/start.ld`).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime-min=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-min-offline=-Wl,-headerpad,0x100");
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("musl") {
        let bin = "cargo::rustc-link-arg-bin=hd-runtime-min-offline";
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
            // `__clear_cache`, which Rust's own runtime library lacks.
            println!("{bin}=-lgcc");
        } else {
            // Relocations as a bitmap: 1 KB in place of 48 that each start
            // reads. Rust's static executables for ARM64 have none.
            println!("{bin}=-Wl,-z,pack-relative-relocs");
        }
        let script = "src/bin/static_runtime/start.ld";
        println!("cargo::rerun-if-changed={script}");
        // `scripts/runtime-order.ts` makes the list from a build without it.
        println!("cargo::rerun-if-env-changed=HD_RUNTIME_UNORDERED");
        if std::env::var_os("HD_RUNTIME_UNORDERED").is_some() {
            println!("cargo::rerun-if-env-changed=HD_RUNTIME_MAP");
            if let Ok(map) = std::env::var("HD_RUNTIME_MAP") {
                println!("{bin}=-Wl,-Map,{map}");
            }
            return;
        }
        let root = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it");
        println!("{bin}=-Wl,-T,{root}/{script}");
    }
}

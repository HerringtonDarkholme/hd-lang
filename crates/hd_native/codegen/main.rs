//! Compiles hd's front stage to machine code for the target: its module is
//! written as Rust (`translate.rs`) and compiled by the `rustc` that builds
//! `hd` (`compile.rs`), as crates that this one links.
//!
//! A build that does not optimize this crate makes none: the release tests'
//! (the workspace's `Cargo.toml`), or one with debug assertions, which runs its
//! stages on Node (crates/README.md, "Wasmtime Engine").
//!
//! cost: five processor minutes for each build of a changed stage.

mod compile;
mod translate;

use compile::Compiler;

/// How many crates hold the stage's functions.
const PARTS: usize = 12;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|why| panic!("{name}: {why}"))
}

fn main() {
    println!("cargo::rerun-if-changed=codegen");
    println!("cargo::rustc-check-cfg=cfg(native)");
    let level = variable("OPT_LEVEL");
    if level == "0" || std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some() {
        return;
    }
    let module = variable("DEP_HD_STAGES_FRONT");
    println!("cargo::rerun-if-changed={module}");
    let wasm = std::fs::read(&module).unwrap_or_else(|why| panic!("{module}: {why}"));
    let sources = translate::translate(&wasm, PARTS)
        .unwrap_or_else(|why| panic!("hd's front stage has no Rust form: {why}"));
    let mut flags = vec![
        format!("--target={}", variable("TARGET")),
        format!("-Copt-level={level}"),
        format!("-Cpanic={}", variable("CARGO_CFG_PANIC")),
    ];
    // The flags of the build, such as the target's processor.
    let given = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let given = given.split('\u{1f}').filter(|flag| !flag.is_empty());
    flags.extend(given.map(str::to_owned));
    let out = variable("OUT_DIR");
    let compiler = Compiler {
        rustc: variable("RUSTC"),
        out: out.clone().into(),
        flags,
        jobs: variable("NUM_JOBS").parse().unwrap_or(1),
    };
    compiler.compile(&sources);
    println!("cargo::rustc-link-search={out}");
    println!("cargo::rustc-cfg=native");
}

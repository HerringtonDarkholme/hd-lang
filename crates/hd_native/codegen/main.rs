//! Compiles the stages that a build runs to machine code for the target:
//! each one's module is written as Rust (`translate.rs`) and compiled by the
//! `rustc` that builds `hd` (`compile.rs`), as crates that this one links.
//!
//! A build that does not optimize this crate makes none: the release tests'
//! (the workspace's `Cargo.toml`), or one with debug assertions, which runs its
//! stages on Node (crates/README.md, "Wasmtime Engine").
//!
//! cost: eight processor minutes for each build of changed stages, or a read
//! of 34 libraries where the build's `RUSTC_WRAPPER` kept them.

mod compile;
mod translate;

use compile::Compiler;

/// Each stage, and how many crates hold its functions: one for each 800 KB of
/// its module.
const STAGES: [(&str, usize); 4] = [("front", 12), ("opt", 7), ("code", 7), ("host_abi", 1)];

/// How often each branch of the stages ran (`scripts/hd-profile.sh`), which
/// `rustc` lays their code out by. Only a published package has it
/// (`tools/src/publish_crates.hd`): a release gives the profile of all of
/// `hd` in its flags.
const PROFILE: &str = "profile/stages.profdata";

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
    let stages = STAGES.map(|(stage, parts)| {
        let module = variable(&format!("DEP_HD_STAGES_{}", stage.to_uppercase()));
        println!("cargo::rerun-if-changed={module}");
        let wasm = std::fs::read(&module).unwrap_or_else(|why| panic!("{module}: {why}"));
        let sources = translate::translate(stage, &wasm, parts)
            .unwrap_or_else(|why| panic!("hd's {stage} stage has no Rust form: {why}"));
        (stage, sources)
    });
    let mut flags = vec![
        format!("--target={}", variable("TARGET")),
        format!("-Copt-level={level}"),
        format!("-Cpanic={}", variable("CARGO_CFG_PANIC")),
    ];
    // The flags of the build, such as the target's processor.
    let given = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let given = given.split('\u{1f}').filter(|flag| !flag.is_empty());
    let given: Vec<String> = given.map(str::to_owned).collect();
    let profile = std::path::Path::new(&variable("CARGO_MANIFEST_DIR")).join(PROFILE);
    // One profile at a time: the build's own flags win. Another version of
    // `rustc` uses it for each function that it compiles to the same branches,
    // 857 of 910 with 1.98, and one that cannot read it builds without it.
    if profile.is_file() && !given.iter().any(|flag| flag.contains("profile-")) {
        println!("cargo::rerun-if-changed={PROFILE}");
        flags.push(format!("-Cprofile-use={}", profile.display()));
    }
    flags.extend(given);
    let out = variable("OUT_DIR");
    let compiler = Compiler {
        rustc: variable("RUSTC"),
        // Cargo gives a build script the wrapper of its own runs.
        wrapper: (std::env::var("RUSTC_WRAPPER").ok()).filter(|wrapper| !wrapper.is_empty()),
        out: out.clone().into(),
        flags,
        jobs: variable("NUM_JOBS").parse().unwrap_or(1),
    };
    compiler.compile(&stages);
    println!("cargo::rustc-link-search={out}");
    println!("cargo::rustc-cfg=native");
}

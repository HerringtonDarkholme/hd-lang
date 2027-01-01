//! Compiles the stages that a build runs to machine code for the target:
//! each one's module is written as Rust (`translate.rs`) and compiled by the
//! `rustc` that builds `hd` (`compile.rs`), as crates that this one links.
//!
//! A build that does not optimize this crate makes none: the `release`
//! profile's outside CI's Linux tests (the workspace's `Cargo.toml`), or one
//! with debug assertions, which runs its stages on Node (crates/README.md,
//! "Wasmtime Engine").
//!
//! cost: ten processor minutes for a build of all the stages. Under a compiler
//! cache, as CI has one, that of the stages that changed.

use std::fmt::Write as _;
use std::hash::Hasher as _;

mod compile;
mod names;
mod translate;

use compile::Compiler;

/// Each stage, and how many crates hold its functions: one for each 800 KB of
/// its module.
const STAGES: [(&str, usize); 5] = [
    ("front", 12),
    ("opt", 7),
    ("code", 7),
    ("host_abi", 1),
    ("cache", 1),
];

/// How often each branch of the stages ran (`scripts/hd-profile.sh`), which
/// `rustc` lays their code out by. A published package has it
/// (`tools/src/publish_crates.hd`), and so has CI's build for Linux, of an
/// earlier commit (`.github/workflows/test.yml`): a release gives the profile
/// of all of `hd` in its flags.
const PROFILE: &str = "profile/stages.profdata";

/// The variable that names the folder where the stages of this build write how
/// often each of their branches ran, for that profile. They alone count: the
/// rest of `hd` is compiled as in any other build.
const COUNTS: &str = "HD_STAGES_COUNTS";

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|why| panic!("{name}: {why}"))
}

/// The hash of the libraries in `out` that this crate links by name.
/// cost: one read of each, under 5 MB in all.
fn linked(out: &str) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    let roots = STAGES.map(|(stage, _)| format!("{stage}_root"));
    for name in roots.iter().map(String::as_str).chain(["native_rt"]) {
        let library = std::path::Path::new(out).join(format!("libhd_{name}.rlib"));
        let bytes = std::fs::read(&library);
        hash.write(&bytes.unwrap_or_else(|why| panic!("{}: {why}", library.display())));
    }
    hash.finish()
}

fn stage_path(stage: &str) -> std::path::PathBuf {
    let file = format!("{stage}.wasm");
    ["DEP_HD_STAGES_DIR", "DEP_HD_STAGES_CODE_DIR"]
        .into_iter()
        .filter_map(|v| {
            std::env::var(v)
                .ok()
                .map(|d| std::path::Path::new(&d).join(&file))
        })
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            std::path::PathBuf::from(variable("CARGO_MANIFEST_DIR"))
                .join("../../target/stages")
                .join(file)
        })
}

fn main() {
    println!("cargo::rerun-if-changed=codegen");
    println!("cargo::rerun-if-env-changed=HD_NATIVE_STAGES");
    println!("cargo::rustc-check-cfg=cfg(native)");
    let level = variable("OPT_LEVEL");
    if level == "0"
        || std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some()
        || std::env::var("HD_NATIVE_STAGES").as_deref() == Ok("0")
    {
        println!("cargo::metadata=held=");
        return;
    }
    let mut hashes = String::from(
        "pub(crate) fn stage_hash(made: super::Made) -> hd_base::Hash128 { match made {\n",
    );
    let mut held_meta = Vec::with_capacity(STAGES.len());
    let variants = ["Front", "Opt", "Code", "HostAbi", "Cache"];
    let stages: [(&str, _); STAGES.len()] = std::array::from_fn(|i| {
        let (stage, parts) = STAGES[i];
        let module = stage_path(stage);
        println!("cargo::rerun-if-changed={}", module.display());
        let wasm = std::fs::read(&module).unwrap_or_else(|why| {
            panic!(
                "{}: {why}\nin a checkout, run: bash scripts/build-stages.sh",
                module.display()
            )
        });
        let digest = hd_base::hash128(&wasm);
        held_meta.push(format!("{stage}:{:032x}", digest.0));
        let _ = writeln!(
            hashes,
            "    super::Made::{} => hd_base::Hash128(0x{:032x}),",
            variants[i], digest.0
        );
        let sources = translate::translate(stage, &wasm, parts)
            .unwrap_or_else(|why| panic!("hd's {stage} stage has no Rust form: {why}"));
        (stage, sources)
    });
    println!("cargo::metadata=held={}", held_meta.join(","));
    hashes.push_str("} }\n");
    std::fs::write(
        std::path::Path::new(&variable("OUT_DIR")).join("stage_hashes.rs"),
        hashes,
    )
    .expect("write stage_hashes.rs");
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
    println!("cargo::rerun-if-env-changed={COUNTS}");
    if let Some(counts) = std::env::var_os(COUNTS) {
        flags.push(format!("-Cprofile-generate={}", counts.display()));
    }
    flags.extend(given);
    // One profile at a time: the build's own flags win. Another version of
    // `rustc` uses it for each function that it compiles to the same branches,
    // 857 of 910 with 1.98, and one that cannot read it builds without it.
    if profile.is_file() && !flags.iter().any(|flag| flag.contains("profile-")) {
        println!("cargo::rerun-if-changed={PROFILE}");
        flags.push(format!("-Cprofile-use={}", profile.display()));
    }
    let out = variable("OUT_DIR");
    let compiler = Compiler {
        wrapper: std::env::var("RUSTC_WRAPPER")
            .ok()
            .filter(|wrapper| !wrapper.is_empty()),
        rustc: variable("RUSTC"),
        out: out.clone().into(),
        flags,
        jobs: variable("NUM_JOBS").parse().unwrap_or(1),
    };
    compiler.compile(&stages);
    println!("cargo::rustc-link-search={out}");
    // `sccache` hashes the crates that `--extern` names, not those that a
    // search path has: without this flag it gives the `hd_native` of other
    // stages, which `rustc` then refuses to link (E0460).
    println!("cargo::rustc-cfg=stages=\"{:016x}\"", linked(&out));
    println!("cargo::rustc-cfg=native");
}

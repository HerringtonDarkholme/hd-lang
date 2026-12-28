//! Records where a checkout keeps its built stages (`target/stages`), or where
//! a published package holds them (`stages/`, passed as `DEP_HD_STAGES_DIR`).
//! No stage `.wasm` is embedded into normal builds or tests: editing `selfhost/`
//! never reruns this script. Only `feature = "page"` (`hd_web`) packs `page.wasm`,
//! and only `feature = "node"` embeds the stripped Node host (`host/*.ts`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_NODE").is_some() {
        embed_host();
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let staged = manifest.join("stages");
    let root = manifest
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let mut code = if staged.is_dir() {
        println!("cargo::rerun-if-changed={}", staged.display());
        println!("cargo::metadata=dir={}", staged.display());
        "pub const DEV_STAGES_DIR: Option<&str> = None;\n".to_owned()
    } else {
        format!(
            "pub const DEV_STAGES_DIR: Option<&str> = Some({:?});\n",
            root.join("target/stages").to_string_lossy()
        )
    };
    if std::env::var_os("CARGO_FEATURE_PAGE").is_some() {
        code.push_str(&pack(root, &out));
    }
    std::fs::write(out.join("stages.rs"), code).expect("write stages.rs");
}

fn run_node(script: &Path, args: &[&Path], what: &str) -> String {
    let output = Command::new("node")
        .arg("--no-warnings")
        .arg(script)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{what} runs `node` on PATH: {e}"));
    assert!(
        output.status.success(),
        "{} failed: {}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn pack(root: &Path, out: &Path) -> String {
    let page = root.join("target/stages/page.wasm");
    assert!(
        page.is_file(),
        "hd's page.wasm is missing at {}; run: bash scripts/build-stages.sh",
        page.display()
    );
    let script = root.join("scripts/pack-stage.ts");
    println!("cargo::rerun-if-changed={}", page.display());
    println!("cargo::rerun-if-changed={}", script.display());
    let packed = out.join("page.zst");
    let len: usize = run_node(&script, &[&packed, &page], "packing the page's stages")
        .trim()
        .parse()
        .expect("length");
    format!(
        "#[allow(clippy::unreadable_literal)]\npub mod packed {{\n\
         pub const FRAME: &[u8] = include_bytes!({:?});\n\
         pub const PAGE: core::ops::Range<usize> = 0..{len};\n}}\n",
        packed.display().to_string()
    )
}

const LISTING: &str = "ship-host.txt";

fn embed_host() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let staged = Path::new(&manifest).join("host");
    let (host, listing) = if staged.is_dir() {
        println!("cargo::rerun-if-changed={}", staged.display());
        let listing = std::fs::read_to_string(staged.join(LISTING))
            .unwrap_or_else(|e| panic!("the staged host has no {LISTING}: {e}"));
        (staged, listing)
    } else {
        let host = Path::new(&out_dir).join("host");
        let _ = std::fs::remove_dir_all(&host);
        let script = Path::new(&manifest).join("../../scripts/ship-host.ts");
        let listing = run_node(&script, &[&host], "stripping the host");
        (host, listing)
    };
    let mut code = String::from("pub const HOST: &[(&str, &str)] = &[\n");
    let mut engine = None;
    for line in listing.lines() {
        if let Some(name) = line.strip_prefix("out ") {
            let _ = writeln!(
                code,
                "    ({name:?}, include_str!({:?})),",
                host.join(name).display()
            );
        } else if let Some(version) = line.strip_prefix("node ") {
            engine = Some(version.to_owned());
        } else if let Some(source) = line.strip_prefix("src ") {
            println!(
                "cargo::rerun-if-changed={}",
                Path::new(&manifest).join("../..").join(source).display()
            );
        } else {
            panic!("ship-host.ts printed an unknown line: {line}");
        }
    }
    let engine = engine.expect("ship-host.ts prints the `node` engine line");
    let _ = writeln!(code, "];\npub const NODE_ENGINE: &str = {engine:?};");
    std::fs::write(Path::new(&out_dir).join("host.rs"), code).expect("write host.rs");
}

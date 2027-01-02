//! Names the target for `node.rs`, and embeds the Node host (`host/*.ts`) without its
//! types.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

fn main() {
    // The target triple whose `native/<target-triple>/` folder a C provider's
    // library is found in (`cli.host.c.file`).
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    println!("cargo::rerun-if-changed=build.rs");
    embed_host();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo::rustc-link-arg-bin=hd-runtime=-Wl,-headerpad,0x100");
        println!("cargo::rustc-link-arg-bin=hd-runtime-offline=-Wl,-headerpad,0x100");
    }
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
    let (mut engine, mut hash) = (None, None);
    for line in listing.lines() {
        if let Some(name) = line.strip_prefix("out ") {
            let _ = writeln!(
                code,
                "    ({name:?}, include_str!({:?})),",
                host.join(name).display()
            );
        } else if let Some(version) = line.strip_prefix("node ") {
            engine = Some(version.to_owned());
        } else if let Some(hex) = line.strip_prefix("hash ") {
            hash = Some(hex.to_owned());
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
    let hash = hash.expect("ship-host.ts prints the hash of the host");
    let _ = writeln!(
        code,
        "];\npub const NODE_ENGINE: &str = {engine:?};\npub const HOST_HASH: &str = {hash:?};"
    );
    std::fs::write(Path::new(&out_dir).join("host.rs"), code).expect("write host.rs");
}

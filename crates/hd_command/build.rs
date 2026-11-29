//! Embeds the Node host (`host/*.ts`) as plain JavaScript (#1697).
//!
//! Node strips a `.ts` module's types with a Wasm module of its own, which
//! costs every fresh process about 50 ms at V8's default tier and 350 ms
//! with `--no-liftoff`. `hd` writes the host to a fresh directory per run,
//! so no compile cache can keep the stripped text. The build strips it
//! once instead, with Node's own stripper (`scripts/ship-host.ts`), and
//! `node.rs` embeds the result as `HOST`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The listing `scripts/ship-host.ts` prints, kept beside a staged host.
const LISTING: &str = "ship-host.txt";

fn main() {
    // The target triple whose `native/<target-triple>/` folder a C provider's
    // library is found in (`cli.host.c.file`).
    println!(
        "cargo::rustc-env=HD_TARGET_TRIPLE={}",
        std::env::var("TARGET").expect("TARGET")
    );
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    // A published package holds the host already stripped, as `host/`:
    // `scripts/publish-crates.ts` stages it, so `cargo install hd-lang` needs
    // no Node and reads nothing outside the package. A checkout never has
    // that directory, because the script stages outside the source tree.
    let staged = Path::new(&manifest).join("host");
    let (host, listing) = if staged.is_dir() {
        println!("cargo::rerun-if-changed={}", staged.display());
        let listing = std::fs::read_to_string(staged.join(LISTING))
            .unwrap_or_else(|e| panic!("the staged host has no {LISTING}: {e}"));
        (staged, listing)
    } else {
        strip_host(&manifest)
    };
    let mut code = String::from(
        "/// The Node host's modules as plain JavaScript, by their path in the\n\
         /// directory a run writes them to (`build.rs`).\n\
         pub(crate) const HOST: &[(&str, &str)] = &[\n",
    );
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
    code.push_str("];\n");
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    if let Some(addon) = console_addon(&manifest, Path::new(&out_dir)) {
        let _ = writeln!(
            code,
            "pub(crate) const NODE_CONSOLE_ADDON: &[u8] = include_bytes!({:?});",
            addon.display().to_string()
        );
    } else {
        code.push_str("pub(crate) const NODE_CONSOLE_ADDON: &[u8] = &[];\n");
    }
    let engine = engine.expect("ship-host.ts prints the `node` engine line");
    let _ = writeln!(
        code,
        "/// The oldest Node `hd test` runs on: package.json's `engines.node`.\n\
         pub(crate) const NODE_ENGINE: &str = {engine:?};"
    );
    std::fs::write(Path::new(&out_dir).join("host.rs"), code).expect("write host.rs");
}

/// Strips the checkout's host into `OUT_DIR/host` with Node, and returns
/// that directory and the script's listing.
fn strip_host(manifest: &str) -> (PathBuf, String) {
    let repository = Path::new(manifest).join("../..");
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let host = Path::new(&out_dir).join("host");
    // A module the host no longer loads must not linger in the embedded set.
    let _ = std::fs::remove_dir_all(&host);
    let script = repository.join("scripts/ship-host.ts");
    let output = Command::new("node")
        .arg("--no-warnings")
        .arg(&script)
        .arg(&host)
        .output()
        .unwrap_or_else(|e| {
            panic!("building hd_command runs Node to strip the host's types (`node` on PATH): {e}")
        });
    assert!(
        output.status.success(),
        "{} failed: {}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let listing = String::from_utf8(output.stdout).expect("ship-host.ts prints UTF-8");
    (host, listing)
}

/// One Node-API function, built with the target's C compiler. The declarations
/// live in the source, so a published crate needs neither Node headers nor Node.
fn console_addon(manifest: &str, out: &Path) -> Option<PathBuf> {
    if std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "wasm")) {
        return None;
    }
    let source = Path::new(manifest).join("src/node_console.c");
    println!("cargo::rerun-if-changed={}", source.display());
    let addon = out.join("console-size.node");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        // Node may run natively while an x86 hd runs under Rosetta, or vice
        // versa. Both supported macOS slices keep that existing engine choice.
        let mut slices = Vec::new();
        for (target, name) in [
            ("x86_64-apple-darwin", "x64"),
            ("aarch64-apple-darwin", "arm64"),
        ] {
            let slice = out.join(format!("console-size-{name}.node"));
            compile_console_addon(&source, out, &slice, Some(target));
            slices.push(slice);
        }
        let output = Command::new("lipo")
            .arg("-create")
            .args(slices)
            .arg("-output")
            .arg(&addon)
            .output()
            .unwrap_or_else(|error| {
                panic!("cannot invoke lipo for the Node console binding: {error}")
            });
        assert!(
            output.status.success(),
            "Node console binding lipo: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    } else {
        compile_console_addon(&source, out, &addon, None);
    }
    Some(addon)
}

fn compile_console_addon(source: &Path, out: &Path, addon: &Path, target: Option<&str>) {
    let mut build = cc::Build::new();
    build.std("c11").debug(false).opt_level(2).pic(true);
    if let Some(target) = target {
        build.target(target);
    }
    let tool = build.get_compiler();
    let mut command = tool.to_command();
    if tool.is_like_msvc() {
        command
            .arg("/LD")
            .arg(source)
            .arg(format!("/Fo{}", out.join("console-size.obj").display()))
            .arg(format!("/Fe{}", addon.display()))
            .arg("/link")
            .arg("/INCREMENTAL:NO")
            .arg("/Brepro")
            .arg("kernel32.lib")
            .arg(format!(
                "/IMPLIB:{}",
                out.join("console-size.lib").display()
            ))
            .arg(format!("/PDB:{}", out.join("console-size.pdb").display()));
    } else {
        if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
            command.args(["-bundle", "-Wl,-undefined,dynamic_lookup"]);
        } else {
            // Resolve libc and Node-API in Node, including when hd uses musl.
            // Darwin bundles instead need their normal libSystem linkage.
            command.args(["-nostdlib", "-shared"]);
        }
        command.arg(source).arg("-o").arg(addon);
    }
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("cannot invoke the Node console binding compiler: {error}"));
    assert!(
        output.status.success(),
        "Node console binding: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

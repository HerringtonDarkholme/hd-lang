//! Embeds the modules `scripts/build-stages.sh` wrote to `target/stages/`,
//! or those a published package holds in `stages/`. A module whose recorded
//! inputs are not the checkout's is not used. In CI a missing or old one
//! fails the build, so no job can run without the stages.
//!
//! It embeds the Node host that runs them too (`host/*.ts`).
//!
//! It never builds a stage: that takes the last release, and a build script
//! that used the network would fail offline.
//!
//! cost: one read of each input, about 40 files, when one changed.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if std::env::var_os("CARGO_FEATURE_NODE").is_some() {
        embed_host();
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    println!("cargo::rerun-if-env-changed=CI");
    let staged = manifest.join("stages");
    let root = manifest.join("../..");
    let published = staged.is_dir();
    let listed = if published {
        watch(&staged);
        staged.join("STAGES")
    } else {
        root.join("selfhost/STAGES")
    };
    watch(&listed);
    let list =
        std::fs::read_to_string(&listed).unwrap_or_else(|e| panic!("{}: {e}", listed.display()));
    let page = std::env::var_os("CARGO_FEATURE_PAGE").is_some();
    let (mut code, mut all, mut packed) = (String::new(), String::new(), String::new());
    for line in list.lines().filter(|l| !l.starts_with('#')) {
        let Some((name, inputs)) = line.split_once(':') else {
            continue;
        };
        let module = if published {
            Ok(staged.join(format!("{name}.wasm")))
        } else {
            built(&root, name, inputs)
        };
        let item = name.to_uppercase();
        let mut packs = page && PAGE.contains(&name);
        let value = match module {
            Ok(path) => {
                // A copy, so a later build of the stage cannot change what
                // this crate's unchanged source embeds.
                let kept = out.join(format!("{name}.wasm"));
                std::fs::copy(&path, &kept).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                if std::mem::take(&mut packs) {
                    let bytes = pack(&root, &kept);
                    let _ = writeln!(
                        packed,
                        "pub const {item}: crate::Stage = Ok(include_bytes!({:?}));",
                        bytes.display().to_string()
                    );
                }
                format!("Ok(include_bytes!({:?}))", kept.display().to_string())
            }
            Err(why) => {
                let why = format!(
                    "this build has no `{name}` stage: {why}; run scripts/build-stages.sh and build again"
                );
                assert!(std::env::var_os("CI").is_none(), "{why}");
                println!("cargo::warning={why}");
                format!("Err({why:?})")
            }
        };
        let _ = writeln!(
            code,
            "/// The `{name}` stage (`selfhost/src/bin/{name}_stage.hd`).\npub const {item}: Stage = {value};"
        );
        if packs {
            let _ = writeln!(packed, "pub const {item}: crate::Stage = super::{item};");
        }
        let _ = write!(all, "({name:?}, {item}), ");
    }
    let _ = writeln!(
        code,
        "/// Every stage by its name.\npub const ALL: &[(&str, Stage)] = &[{all}];"
    );
    if page {
        let _ = writeln!(
            code,
            "/// The page's stages as `scripts/pack-stage.ts` stores them.\npub mod packed {{\n{packed}}}"
        );
    }
    std::fs::write(out.join("stages.rs"), code).expect("write stages.rs");
}

/// The stages that the page's compiler holds.
const PAGE: [&str; 3] = ["page_syntax", "page_doc", "code"];

/// Writes the packed form of `module` beside it, with Node.
///
/// cost: about 3 s for the 6 MB of the code stage, once per module.
fn pack(root: &Path, module: &Path) -> PathBuf {
    let script = root.join("scripts/pack-stage.ts");
    watch(&script);
    let packed = module.with_extension("wasm.zst");
    let output = Command::new("node")
        .arg("--no-warnings")
        .args([&script, module, &packed])
        .output()
        .unwrap_or_else(|e| panic!("packing a stage for the page runs `node` on PATH: {e}"));
    assert!(
        output.status.success(),
        "{} failed: {}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    packed
}

fn watch(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
}

/// The module built from the checkout's `inputs`, or why there is none.
fn built(root: &Path, name: &str, inputs: &str) -> Result<PathBuf, String> {
    let selfhost = root.join("selfhost");
    let module = root.join(format!("target/stages/{name}.wasm"));
    let recorded = root.join(format!("target/stages/{name}.inputs"));
    watch(&recorded);
    // The script's order: `LC_ALL=C sort`, by bytes.
    let mut files = BTreeSet::new();
    let mut pending: Vec<String> = inputs.split_whitespace().map(str::to_owned).collect();
    while let Some(input) = pending.pop() {
        let path = selfhost.join(&input);
        watch(&path);
        if path.is_dir() {
            // cost: each folder of the stage's inputs once.
            for entry in std::fs::read_dir(&path).map_err(|e| format!("{input}: {e}"))? {
                let entry = entry.map_err(|e| format!("{input}: {e}"))?;
                pending.push(format!("{input}/{}", entry.file_name().to_string_lossy()));
            }
        } else {
            files.insert(input);
        }
    }
    let pin = "STAGE0".to_owned();
    watch(&selfhost.join(&pin));
    let mut now = Vec::new();
    for file in std::iter::once(&pin).chain(&files) {
        now.extend_from_slice(format!("== {file}\n").as_bytes());
        now.extend(std::fs::read(selfhost.join(file)).map_err(|e| format!("{file}: {e}"))?);
    }
    match std::fs::read(&recorded) {
        Ok(then) if then == now && module.is_file() => Ok(module),
        Ok(_) => Err("its sources changed since it was built".to_owned()),
        Err(_) => Err("it has not been built".to_owned()),
    }
}

/// The listing `scripts/ship-host.ts` prints, kept beside a staged host.
const LISTING: &str = "ship-host.txt";

/// Writes `OUT_DIR/host.rs`, the Node host's modules.
///
/// Node strips a `.ts` module's types with a Wasm module of its own, which
/// costs every fresh process about 50 ms at V8's default tier and 350 ms
/// with `--no-liftoff`. `hd` writes the host to a fresh directory per run,
/// so no compile cache can keep the stripped text. The build strips it
/// once instead, with Node's own stripper (`scripts/ship-host.ts`, #1697).
fn embed_host() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    // A published package holds the host already stripped, as `host/`:
    // `tools/src/publish_crates.hd` stages it, so `cargo install hd-lang` needs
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
         pub const HOST: &[(&str, &str)] = &[\n",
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
    let engine = engine.expect("ship-host.ts prints the `node` engine line");
    let _ = writeln!(
        code,
        "/// The oldest Node `hd test` runs on: package.json's `engines.node`.\n\
         pub const NODE_ENGINE: &str = {engine:?};"
    );
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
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
            panic!("building hd_stages runs Node to strip the host's types (`node` on PATH): {e}")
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

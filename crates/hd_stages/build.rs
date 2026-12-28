//! Embeds the modules `scripts/build-stages.sh` wrote to `target/stages/`,
//! or those that the published packages hold in `stages/`, this one and
//! `hd_stages_code`. A module whose recorded
//! inputs are not the checkout's is not used: a missing or old one fails the
//! build, since `hd` has no other parser.
//!
//! It embeds the Node host that runs them too (`host/*.ts`), and gives
//! `crates/hd_driver/build.rs` the path of std's manifest and bundle, as
//! `DEP_HD_STAGES_STD_FILES`: that script lexes nothing.
//!
//! It never builds a stage: that takes the last release, and a build script
//! that used the network would fail offline.
//!
//! cost: one read of each input, about 140 files, std's among them, when one
//! changed.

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
    let (mut code, mut all) = (String::new(), String::new());
    for line in list.lines().filter(|l| !l.starts_with('#')) {
        let Some((name, inputs)) = line.split_once(':') else {
            continue;
        };
        // Only the website's compiler runs it.
        if PAGE.contains(&name) && std::env::var_os("CARGO_FEATURE_PAGE").is_none() {
            continue;
        }
        // The files after `of`, which make no stage.
        let (inputs, texts) = inputs.split_once(" of ").unwrap_or((inputs, ""));
        let files = format!("src/bin/{name}_files.hd");
        let files = inputs.split_whitespace().any(|input| input == files);
        let made = format!("{name}.{}", if files { "files" } else { "wasm" });
        let path = if published {
            packaged(&staged, &made)
        } else {
            built(&root, name, &made, [inputs, texts]).unwrap_or_else(|why| {
                panic!(
                    "hd's {made}: {why}\n\
                     in a checkout, run this and build again: bash scripts/build-stages.sh\n\
                     to install hd, run: cargo install --locked hd-lang"
                )
            })
        };
        // A copy, so a later build of the stage cannot change what this
        // crate's unchanged source embeds.
        let kept = out.join(&made);
        std::fs::copy(&path, &kept).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if files {
            println!("cargo::metadata={name}_files={}", kept.display());
            continue;
        }
        // `hd_native`'s build script compiles one to machine code.
        println!("cargo::metadata={name}={}", kept.display());
        let item = name.to_uppercase();
        let value = format!("include_bytes!({:?})", kept.display().to_string());
        let _ = writeln!(
            code,
            "/// The module of `{name}` in `selfhost/STAGES`.\npub const {item}: &[u8] = {value};"
        );
        let _ = write!(all, "({name:?}, {item}), ");
    }
    let _ = writeln!(
        code,
        "/// Every stage by its name.\npub const ALL: &[(&str, &[u8])] = &[{all}];"
    );
    if std::env::var_os("CARGO_FEATURE_PAGE").is_some() {
        code.push_str(&pack(&root, &out));
    }
    std::fs::write(out.join("stages.rs"), code).expect("write stages.rs");
}

/// The file `made` of a published package: this one's, whose folder is
/// `staged`, or that of `hd_stages_code`.
fn packaged(staged: &Path, made: &str) -> PathBuf {
    let own = staged.join(made);
    if own.is_file() {
        return own;
    }
    let other = std::env::var("DEP_HD_STAGES_CODE_DIR").expect("hd_stages_code holds modules");
    Path::new(&other).join(made)
}

/// The stages that the page's compiler holds: one module, since a frame of
/// one for each stage is 58 KB larger.
const PAGE: [&str; 1] = ["page"];

/// Writes the page's modules, the copies in `out`, as one packed file there,
/// with Node, and gives the source that names it and where each one is in it.
///
/// cost: about 4 s for the 7 MB of the modules, once per set of them.
fn pack(root: &Path, out: &Path) -> String {
    let script = root.join("scripts/pack-stage.ts");
    watch(&script);
    let packed = out.join("page.zst");
    let output = Command::new("node")
        .arg("--no-warnings")
        .args([&script, &packed])
        .args(PAGE.map(|name| out.join(format!("{name}.wasm"))))
        .output()
        .unwrap_or_else(|e| panic!("packing the page's stages runs `node` on PATH: {e}"));
    assert!(
        output.status.success(),
        "{} failed: {}",
        script.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut code = format!(
        "/// The page's stages as `scripts/pack-stage.ts` stores them.\n\
         #[allow(clippy::unreadable_literal)]\n\
         pub mod packed {{\n\
         /// Their modules, one after another, as one Zstandard frame.\n\
         pub const FRAME: &[u8] = include_bytes!({:?});\n",
        packed.display().to_string()
    );
    let lengths = String::from_utf8(output.stdout).expect("pack-stage.ts prints UTF-8");
    let mut at = 0;
    for (name, len) in PAGE.iter().zip(lengths.lines()) {
        let len: usize = len.parse().expect("pack-stage.ts prints lengths");
        let _ = writeln!(
            code,
            "/// The `{name}` stage's bytes in the unpacked frame.\n\
             pub const {}: core::ops::Range<usize> = {at}..{};",
            name.to_uppercase(),
            at + len
        );
        at += len;
    }
    code.push_str("}\n");
    code
}

fn watch(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
}

/// The file `made` from the checkout's `inputs`, those of `selfhost/` and
/// those of the checkout's root, or why there is none.
fn built(root: &Path, name: &str, made: &str, inputs: [&str; 2]) -> Result<PathBuf, String> {
    let made = root.join("target/stages").join(made);
    let recorded = root.join(format!("target/stages/{name}.inputs"));
    watch(&recorded);
    // `scripts/engine-profile.sh` changes a module that is built.
    watch(&made);
    let selfhost = root.join("selfhost");
    let pin = "STAGE0".to_owned();
    watch(&selfhost.join(&pin));
    let mut files = vec![(selfhost.join(&pin), pin)];
    let [sources, texts] = inputs;
    files.extend(listed(&selfhost, sources, |_| true)?);
    files.extend(listed(root, texts, |file| {
        file.extension()
            .is_some_and(|e| e == "hd" || e == "md" || e == "contract")
    })?);
    let mut now = Vec::new();
    for (path, file) in files {
        now.extend_from_slice(format!("== {file}\n").as_bytes());
        now.extend(std::fs::read(path).map_err(|e| format!("{file}: {e}"))?);
    }
    // The file each takes is among those above, as its folder is an input.
    for swap in sources.split_whitespace().filter(|i| i.contains('=')) {
        now.extend_from_slice(format!("== {swap}\n").as_bytes());
    }
    match std::fs::read(&recorded) {
        Ok(then) if then == now && made.is_file() => Ok(made),
        Ok(_) => Err("its sources changed since it was built".to_owned()),
        Err(_) => Err("it has not been built".to_owned()),
    }
}

/// The files of `inputs`, each a file or a folder below `from`, that `keep`
/// takes, in the script's order: `LC_ALL=C sort`, by bytes.
fn listed(
    from: &Path,
    inputs: &str,
    keep: fn(&Path) -> bool,
) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = BTreeSet::new();
    let inputs = inputs.split_whitespace().filter(|i| !i.contains('='));
    let mut pending: Vec<String> = inputs.map(str::to_owned).collect();
    while let Some(input) = pending.pop() {
        let path = from.join(&input);
        watch(&path);
        if path.is_dir() {
            // cost: each folder of the inputs once.
            for entry in std::fs::read_dir(&path).map_err(|e| format!("{input}: {e}"))? {
                let entry = entry.map_err(|e| format!("{input}: {e}"))?;
                pending.push(format!("{input}/{}", entry.file_name().to_string_lossy()));
            }
        } else if keep(&path) {
            files.insert(input);
        }
    }
    Ok(files.into_iter().map(|f| (from.join(&f), f)).collect())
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

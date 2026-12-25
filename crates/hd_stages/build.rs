//! Embeds the modules `scripts/build-stages.sh` wrote to `target/stages/`,
//! or those a published package holds in `stages/`. A module whose recorded
//! inputs are not the checkout's is not used: a missing or old one fails the
//! build, since `hd` has no other parser.
//!
//! It embeds the Node host that runs them too (`host/*.ts`), and gives
//! `crates/hd_driver/build.rs` the path of std's tokens and skeletons, as
//! `DEP_HD_STAGES_STD_COLUMNS`: that script lexes nothing.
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
        // The files after `of`, whose columns are no stage.
        let (inputs, texts) = inputs.split_once(" of ").unwrap_or((inputs, ""));
        let made = if texts.is_empty() {
            format!("{name}.wasm")
        } else {
            format!("{name}.columns")
        };
        let path = if published {
            staged.join(&made)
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
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let bytes = if name.starts_with("page_") {
            without_places(&bytes)
        } else {
            bytes
        };
        std::fs::write(&kept, bytes).unwrap_or_else(|e| panic!("{}: {e}", kept.display()));
        if !texts.is_empty() {
            println!("cargo::metadata={name}_columns={}", kept.display());
            continue;
        }
        let item = name.to_uppercase();
        let value = format!("include_bytes!({:?})", kept.display().to_string());
        let _ = writeln!(
            code,
            "/// The `{name}` stage (`selfhost/src/bin/{name}_stage.hd`).\npub const {item}: &[u8] = {value};"
        );
        let _ = write!(all, "({name:?}, {item}), ");
    }
    let _ = writeln!(
        code,
        "/// Every stage by its name.\npub const ALL: &[(&str, &[u8])] = &[{all}];"
    );
    std::fs::write(out.join("stages.rs"), code).expect("write stages.rs");
}

/// `module` without the custom sections that place a panic in its source,
/// a seventh of its compressed bytes: the page's host reads neither, since
/// `hd`'s own Node host is what prints a stage's backtrace.
fn without_places(module: &[u8]) -> Vec<u8> {
    let (mut kept, mut rest) = (module[..8].to_vec(), &module[8..]);
    // The `u32` at the start of `bytes`, and what follows it.
    let leb = |bytes: &[u8]| {
        let len = 1 + bytes.iter().take_while(|b| **b >= 0x80).count();
        let digits = bytes[..len].iter().rev();
        let n = digits.fold(0, |n, b| n << 7 | usize::from(b & 0x7f));
        (n, len)
    };
    while let Some((&id, after)) = rest.split_first() {
        let (size, digits) = leb(after);
        let (section, next) = rest.split_at(1 + digits + size);
        let body = &section[1 + digits..];
        let named = |name: &str| {
            let (len, digits) = leb(body);
            id == 0 && body[digits..][..len] == *name.as_bytes()
        };
        if !named("hd.lines") && !named("hd.positions") {
            kept.extend_from_slice(section);
        }
        rest = next;
    }
    kept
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
    let selfhost = root.join("selfhost");
    let pin = "STAGE0".to_owned();
    watch(&selfhost.join(&pin));
    let mut files = vec![(selfhost.join(&pin), pin)];
    let [sources, texts] = inputs;
    files.extend(listed(&selfhost, sources, |_| true)?);
    files.extend(listed(root, texts, |file| {
        file.extension().is_some_and(|e| e == "hd")
    })?);
    let mut now = Vec::new();
    for (path, file) in files {
        now.extend_from_slice(format!("== {file}\n").as_bytes());
        now.extend(std::fs::read(path).map_err(|e| format!("{file}: {e}"))?);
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
    let mut pending: Vec<String> = inputs.split_whitespace().map(str::to_owned).collect();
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

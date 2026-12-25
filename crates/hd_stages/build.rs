//! Embeds the modules `scripts/build-stages.sh` wrote to `target/stages/`,
//! or those a published package holds in `stages/`. A module whose recorded
//! inputs are not the checkout's is not used. In CI a missing or old one
//! fails the build, so no job can run without the stages.
//!
//! It never builds a stage: that takes the last release, and a build script
//! that used the network would fail offline.
//!
//! cost: one read of each input, about 40 files, when one changed.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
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
    let (mut code, mut all) = (String::new(), String::new());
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
        let value = match module {
            Ok(path) => {
                // A copy, so a later build of the stage cannot change what
                // this crate's unchanged source embeds.
                let kept = out.join(format!("{name}.wasm"));
                std::fs::copy(&path, &kept).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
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
        let _ = write!(all, "({name:?}, {item}), ");
    }
    let _ = writeln!(
        code,
        "/// Every stage by its name.\npub const ALL: &[(&str, Stage)] = &[{all}];"
    );
    std::fs::write(out.join("stages.rs"), code).expect("write stages.rs");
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

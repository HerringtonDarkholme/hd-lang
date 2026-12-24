//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names. `syntax` runs the
//! executable `syntax-stage` of the one `selfhost` package. `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program. The package's other executables print the views the
//! equivalence harness compares. The package ships beside `hd` as std
//! does: `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped
//! executable, else the checkout's. A program's release image is built
//! once, by this `hd`'s Rust stages, and kept in `<cache>/selfhost/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing.

use std::path::{Path, PathBuf};

use hd_driver::selfhost::Ported;

use crate::disk;
use crate::report::Reporter;

/// Selects the stages `HD_SELFHOST` names, building any whose image is
/// missing. Nothing when it is unset or empty.
pub(crate) fn install() -> Result<(), String> {
    let Some(value) = std::env::var_os("HD_SELFHOST") else {
        return Ok(());
    };
    let value = value.to_string_lossy();
    let mut stages = Vec::new();
    for name in value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Some(stage) = Ported::from_name(name) else {
            let known: Vec<&str> = Ported::ALL.iter().map(|p| p.name()).collect();
            return Err(format!(
                "HD_SELFHOST names `{name}`, which is no ported stage; the stages are: {}",
                known.join(", ")
            ));
        };
        if !stages.contains(&stage) {
            stages.push(stage);
        }
    }
    if stages.is_empty() {
        return Ok(());
    }
    let program = Program::of(&stages);
    let (key, image) = image(program)?;
    let runner = crate::engine::stage_runner(&[(program, &image)])?;
    let keys: Vec<_> = stages.iter().map(|s| (*s, key)).collect();
    hd_driver::selfhost::install(runner, &keys)
}

/// The one program that runs the selected stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Program {
    /// The syntax stage alone, an instance per file.
    Syntax,
    /// The parser and the resolver, an instance per run.
    Front,
}

impl Program {
    fn of(stages: &[Ported]) -> Program {
        if stages.contains(&Ported::Resolve) {
            Program::Front
        } else {
            Program::Syntax
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Program::Syntax => "syntax",
            Program::Front => "front",
        }
    }
}

/// Where the `selfhost` package is.
fn package_dir() -> PathBuf {
    std::env::var_os("HD_SELFHOST_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            cfg!(all(feature = "dist", not(debug_assertions), not(test)))
                .then(|| std::env::current_exe().ok())
                .flatten()
                .and_then(|exe| exe.parent().map(|dir| dir.join("selfhost")))
        })
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../selfhost"))
}

/// The key and path of `program`'s release image, built now when the
/// cache has none of that key.
///
/// cost: a warm call loads the stage package's manifest and stamps and
/// hashes its key, O(its files); a cold one builds it, once per key.
fn image(program: Program) -> Result<(hd_base::Hash128, PathBuf), String> {
    let dir = package_dir();
    let name = program.name();
    let span = hd_base::trace::span("phase", || format!("selfhost {name} image key"));
    let what = || format!("the ported `{name}` stage ({})", dir.display());
    if !dir.join("hd.toml").is_file() {
        return Err(format!(
            "{} has no hd.toml; set HD_SELFHOST_PATH to the `selfhost` package",
            what()
        ));
    }
    let package = disk::package_name(&dir).map_err(|e| format!("{}: {e}", what()))?;
    let executable = format!("{name}-stage");
    let Some(entry) = disk::executables(&dir, &package)
        .into_iter()
        .find(|e| e.name == executable)
        .map(|e| e.file)
    else {
        return Err(format!("{} has no executable `{executable}`", what()));
    };
    let mut program = disk::load_package(&dir, &entry).map_err(|e| format!("{}: {e}", what()))?;
    program.only_program(&entry);
    let mut rep = Reporter::stderr(false);
    let key =
        crate::stage_image_key(&program).ok_or_else(|| format!("{}: no build key", what()))?;
    let path = crate::cache_root()
        .join("selfhost")
        .join(format!("{name}-{:032x}.cwasm", key.0));
    drop(span);
    if hd_run::artifact::Native::open(&path).is_ok_and(|image| image.key == key) {
        return Ok((key, path));
    }
    let wasm =
        crate::build_stage(&program, &mut rep).map_err(|_| format!("{} does not build", what()))?;
    let image = crate::engine::precompile(&wasm)
        .and_then(|native| hd_run::artifact::encode(native, &wasm, key))?;
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    crate::publish(&path, &image)?;
    Ok((key, path))
}

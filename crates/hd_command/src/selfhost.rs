//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names. `syntax` runs the
//! executable `syntax-stage` of the one `selfhost` package. `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program; it does `check` too. `check` alone runs `check-stage`,
//! `opt` runs `opt-stage`, `emit` runs `emit-stage` and `link` runs
//! `link-stage`. The package's other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by the stages this `hd` holds, and kept in `<cache>/selfhost/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm.
//!
//! A stage with no Rust implementation in this build (`Ported::alone`)
//! always runs. Unless `HD_SELFHOST` names it, its program is the linker's
//! or the parser's module in the binary (`hd_stages`, built by the last
//! release), which is installed before any other program is built. A build without the Rust resolver can build
//! none, so each other program's module comes from another `hd`
//! ([`built_module`]). Only the native image is made here and cached: a
//! module is Wasm, so the `hd` that built it need not have this one's
//! Wasmtime.

use std::path::{Path, PathBuf};

use hd_driver::selfhost::{Front, Ported};
use hd_stages::Program;

use crate::disk;
use crate::report::Reporter;

/// The module of `program` that this binary holds.
fn embedded(program: Program) -> Option<hd_stages::Stage> {
    match program {
        Program::Syntax => Some(hd_stages::SYNTAX),
        Program::Link => Some(hd_stages::LINK),
        Program::Format => Some(hd_stages::FMT),
        Program::Front | Program::Check | Program::Opt | Program::Emit => None,
    }
}

/// Selects the stages this build has no Rust implementation of, and those
/// `HD_SELFHOST` names, building any whose image is missing.
pub(crate) fn install() -> Result<(), String> {
    let value = std::env::var_os("HD_SELFHOST").unwrap_or_default();
    let value = value.to_string_lossy();
    let held: Vec<Ported> = Ported::ALL.into_iter().filter(|s| s.alone()).collect();
    let mut named = Vec::new();
    for name in value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Some(stage) = Ported::from_name(name) else {
            let known: Vec<&str> = Ported::ALL.iter().map(|p| p.name()).collect();
            return Err(format!(
                "HD_SELFHOST names `{name}`, which is no ported stage; the stages are: {}",
                known.join(", ")
            ));
        };
        named.push(stage);
    }
    // Whether the stages this binary holds make a compiler with its Rust
    // ones, which then builds the others' programs.
    let whole = (held.iter()).all(|s| embedded(program_of(*s, &[])).is_some());
    if whole {
        select(&held, &[], true)?;
        if named.is_empty() {
            return Ok(());
        }
    }
    select(&held, &named, whole)
}

/// Installs the stages `held`, which this build has no Rust implementation
/// of, and those `named`. A program of a named stage is that of the
/// `selfhost` package, built by the stages installed now, or by another `hd`
/// when these are not `whole`.
///
/// cost: a held module's hash, and its image, made once per module; a named
/// stage's as [`image`]'s.
fn select(held: &[Ported], named: &[Ported], whole: bool) -> Result<(), String> {
    let mut stages = held.to_vec();
    stages.extend(named.iter().filter(|s| !held.contains(s)));
    let mut images: Vec<(Program, hd_base::Hash128, PathBuf)> = Vec::new();
    let mut keys = Vec::new();
    for stage in &stages {
        let program = program_of(*stage, &stages);
        // Each program is built once, whichever of its stages are selected.
        let known = images.iter().find(|(p, ..)| *p == program);
        let key = if let Some((_, key, _)) = known {
            *key
        } else {
            let (key, path) = match embedded(program).filter(|_| !named.contains(stage)) {
                Some(module) => module_image(program, module?)?,
                None if whole => image(program)?,
                None => given_image(program)?,
            };
            images.push((program, key, path));
            key
        };
        keys.push((*stage, key));
    }
    let paths: Vec<_> = images.iter().map(|(p, _, path)| (*p, &**path)).collect();
    let runner = crate::engine::stage_runner(&paths, &images_dir())?;
    hd_driver::selfhost::install(runner, &keys);
    Ok(())
}

/// The program that runs `stage` when `selected` are selected.
fn program_of(stage: Ported, selected: &[Ported]) -> Program {
    match stage {
        Ported::Opt => Program::Opt,
        Ported::Resolve => Program::Front,
        // The front stage holds what these two read.
        Ported::Syntax | Ported::Check if selected.contains(&Ported::Resolve) => Program::Front,
        Ported::Check => Program::Check,
        Ported::Syntax => Program::Syntax,
        Ported::Emit => Program::Emit,
        Ported::Link => Program::Link,
    }
}

/// Starts the formatter, whose module is in the binary (`hd_stages`).
///
/// cost: one hash of the module, and its image, made once per module.
pub(crate) fn start_formatter() -> Result<Box<dyn Front>, String> {
    crate::cache_cap()?;
    let (_, path) = module_image(Program::Format, hd_stages::FMT?)?;
    crate::engine::stage_runner(&[(Program::Format, &path)], &images_dir())?.format()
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

/// Where another `hd` puts the module of `program`, by the command
/// [`given_image`]'s errors name.
fn built_module(dir: &Path, program: Program) -> PathBuf {
    dir.join(format!("build/release/files/{}_stage.wasm", program.name()))
}

/// The key and path of the native image of the module another `hd` built
/// of `program`. A module older than a source of the package is refused.
///
/// cost: one stat of each file and folder of the package's `src`, and one
/// read and hash of the module; the native compile runs once per module.
fn given_image(program: Program) -> Result<(hd_base::Hash128, PathBuf), String> {
    let dir = package_dir();
    let dir = hd_base::path::canonicalize(&dir).unwrap_or(dir);
    let name = program.name();
    let module = built_module(&dir, program);
    let refuse = |why: String| {
        format!(
            "this hd is built without some Rust stages, so it cannot build its `{name}` stage, and {}: {why}; in {}, run another hd: `hd build --release --engine {} --format wasm src/bin/{name}_stage.hd`",
            module.display(),
            dir.display(),
            crate::engine::STAGE_ENGINE.name()
        )
    };
    let modified = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let built = std::fs::metadata(&module)
        .and_then(|m| m.modified())
        .map_err(|e| refuse(e.to_string()))?;
    let mut paths = vec![dir.join("hd.toml"), dir.join("src")];
    while let Some(path) = paths.pop() {
        if modified(&path)? > built {
            return Err(refuse(format!("it is older than {}", path.display())));
        }
        if path.is_dir() {
            // cost: one listing of each folder of `src`, about 100 entries, in a
            // build without the Rust stages only.
            let entries =
                std::fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            for entry in entries {
                paths.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
    }
    let wasm = std::fs::read(&module).map_err(|e| refuse(e.to_string()))?;
    module_image(program, &wasm)
}

/// The key and path of the image of `wasm`, the module of `program`.
///
/// cost: one hash of the module; its image is made once per module.
fn module_image(program: Program, wasm: &[u8]) -> Result<(hd_base::Hash128, PathBuf), String> {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(crate::engine::stage_image_key()?);
    key.hash(hd_base::hash128(wasm));
    let key = key.finish();
    let path = image_path(program, key);
    if !crate::engine::has_stage_image(&path, key) {
        publish_image(wasm, key, &path)?;
    }
    Ok((key, path))
}

fn images_dir() -> PathBuf {
    crate::cache_root().join("selfhost")
}

fn image_path(program: Program, key: hd_base::Hash128) -> PathBuf {
    images_dir().join(format!("{}-{:032x}.cwasm", program.name(), key.0))
}

/// Writes the image of `wasm`, of key `key`, to `path`.
fn publish_image(wasm: &[u8], key: hd_base::Hash128, path: &Path) -> Result<(), String> {
    let image = crate::engine::stage_image(wasm, key)?;
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    crate::publish(path, &image)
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
    let mut sources = disk::load_package(&dir, &entry).map_err(|e| format!("{}: {e}", what()))?;
    sources.only_program(&entry);
    let mut rep = Reporter::stderr(false);
    let key =
        crate::stage_image_key(&sources).ok_or_else(|| format!("{}: no build key", what()))?;
    let path = image_path(program, key);
    drop(span);
    if crate::engine::has_stage_image(&path, key) {
        return Ok((key, path));
    }
    let wasm =
        crate::build_stage(&sources, &mut rep).map_err(|_| format!("{} does not build", what()))?;
    publish_image(&wasm, key, &path)?;
    Ok((key, path))
}

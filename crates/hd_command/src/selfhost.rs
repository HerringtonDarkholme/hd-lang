//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names. `syntax` runs the
//! executable `syntax-stage` of the one `selfhost` package. `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program; it does `check` too. `check` alone runs `check-stage`,
//! `opt` runs `opt-stage` and `emit` runs `emit-stage`. The package's other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by this `hd`'s Rust stages, and kept in `<cache>/obj/stages/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm.
//!
//! A build that leaves the Rust implementation of a stage out
//! (`Ported::alone`) always runs the ported one, and can build no program
//! before that one runs, the program of a stage it has in Rust included:
//! each program's module comes from another `hd`, and only the native image
//! is made here and cached. The syntax stage's module is in the binary
//! (`hd_stages`, built by the last release); the others' are at
//! [`built_module`]. Wasm, not a native image, so the `hd` that built it
//! need not have this one's Wasmtime.

use std::path::{Path, PathBuf};

use hd_driver::selfhost::{Front, Ported};
use hd_stages::Program;

use crate::disk;
use crate::report::Reporter;

/// Whether this build leaves out a stage's Rust implementation.
pub(crate) fn alone() -> bool {
    Ported::ALL.into_iter().any(Ported::alone)
}

/// Selects the stages `HD_SELFHOST` names, and those this build has no
/// Rust implementation of, building any whose image is missing. Nothing
/// when there are none.
pub(crate) fn install() -> Result<(), String> {
    let value = std::env::var_os("HD_SELFHOST").unwrap_or_default();
    let value = value.to_string_lossy();
    let mut stages: Vec<Ported> = Ported::ALL.into_iter().filter(|s| s.alone()).collect();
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
    // Each program is built once, whichever of its stages are selected.
    let mut images: Vec<(Program, hd_base::Hash128, PathBuf)> = Vec::new();
    let mut keys = Vec::new();
    for stage in &stages {
        let program = program_of(*stage, &stages);
        let known = images.iter().find(|(p, ..)| *p == program);
        let key = if let Some((_, key, _)) = known {
            *key
        } else {
            let (key, path) = if alone() {
                given_image(program)?
            } else {
                image(program)?
            };
            images.push((program, key, path));
            key
        };
        keys.push((*stage, key));
    }
    let paths: Vec<_> = images.iter().map(|(p, _, path)| (*p, &**path)).collect();
    let runner = crate::engine::stage_runner(&paths, beside(paths[0].1))?;
    hd_driver::selfhost::install(runner, &keys)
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
    }
}

/// Starts the formatter, whose module is in the binary (`hd_stages`).
///
/// cost: one hash of the module, and its image, made once per module.
pub(crate) fn start_formatter() -> Result<Box<dyn Front>, String> {
    crate::cache_cap()?;
    let (_, path) = module_image(Program::Format, hd_stages::FMT?)?;
    crate::engine::stage_runner(&[(Program::Format, &path)], beside(&path))?.format()
}

/// Says how this process runs the package stage, whose module is in the
/// binary too. Its answers are kept with the compiled entries.
///
/// cost: one hash of the module, in a command that reads an `hd.toml`; the
/// rest when the stage starts.
pub(crate) fn install_packages() {
    hd_deps::install(|| hd_deps::Setup {
        start: start_packages,
        key: hd_stages::PACKAGES
            .map_or_else(|why| hd_base::hash128(why.as_bytes()), hd_base::hash128),
        toolchain: disk::TOOLCHAIN,
        kept: Some(|| Box::new(crate::package_store())),
    });
}

/// Starts the package stage. Its instances share one runner, and so on Node
/// one process, one after another.
fn start_packages(settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
    type Runner = std::sync::Arc<dyn hd_driver::selfhost::StageRunner>;
    static RUNNER: std::sync::OnceLock<Result<Runner, String>> = std::sync::OnceLock::new();
    let runner = RUNNER.get_or_init(|| {
        let (_, path) = module_image(Program::Packages, hd_stages::PACKAGES?)?;
        crate::engine::stage_runner(&[(Program::Packages, &path)], beside(&path))
    });
    runner.as_ref().map_err(Clone::clone)?.packages(settings)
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
    if program == Program::Syntax {
        return module_image(program, hd_stages::SYNTAX?);
    }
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
    if crate::engine::has_stage_image(&path, key) {
        return Ok((key, path));
    }
    // Runs that need it together make it once: each waits for the first,
    // whose lock ends with it. Without a lock each makes its own.
    let first = path
        .parent()
        .and_then(|dir| std::fs::create_dir_all(dir).ok())
        .and_then(|()| std::fs::File::create(path.with_extension("lock")).ok())
        .filter(|file| file.lock().is_ok());
    if first.is_some() && crate::engine::has_stage_image(&path, key) {
        return Ok((key, path));
    }
    let Err(why) = publish_image(wasm, key, &path) else {
        return Ok((key, path));
    };
    // A cache that cannot be written leaves the command uncached, as its
    // build is (`crates/hd_cache/DESIGN.md` §5.4).
    let dir = uncached_images().ok_or(why)?;
    let path = dir.join(path.file_name().unwrap_or_default());
    if !crate::engine::has_stage_image(&path, key) {
        publish_image(wasm, key, &path)?;
    }
    Ok((key, path))
}

/// This process's own directory for images, below the system's temporary
/// one, which no other user may write, since an image is code; `None` when
/// that cannot be made either.
static UNCACHED: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

fn uncached_images() -> Option<&'static Path> {
    UNCACHED
        .get_or_init(|| {
            let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
            let name = format!("hd-stages-{}-{since}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let mut make = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
            // Fails when something is there already.
            make.create(&dir).ok().map(|()| dir)
        })
        .as_deref()
}

/// Removes the images this process kept for itself, at its end.
pub(crate) fn finish() {
    if let Some(Some(dir)) = UNCACHED.get() {
        let _ = hd_deps::cache::remove_tree(dir);
    }
}

/// The directory of an image, where the Node host's modules go too.
fn beside(image: &Path) -> &Path {
    image.parent().unwrap_or(Path::new("."))
}

/// Below the compiled cache, so `hd clean --cache` removes the images with
/// the rest of what `hd` compiled (`cli.clean.cache.compiled`).
fn images_dir() -> PathBuf {
    crate::cache_dir().join("stages")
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

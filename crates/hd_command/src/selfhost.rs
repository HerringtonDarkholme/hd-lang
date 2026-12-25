//! The compiler's stages that are written in hd (#3389), as this `hd` runs
//! them (`hd_driver::selfhost`).
//!
//! The front stage, the parser and the resolver, always runs, from the
//! module in the binary (`hd_stages`). `HD_SELFHOST` is a comma list of the
//! stages that run in place of the Rust ones this build still has: `check`,
//! which the front stage does too, and `opt` and `emit`, whose programs are
//! executables of the one `selfhost` package. The package's other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by this `hd` (`hd_driver::selfhost::install_first`), and kept in
//! `<cache>/obj/stages/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm. When the
//! cache takes no file, the command keeps its images in a folder of its own
//! ([`keep`]): a cache changes no command's result (`cli.cache.obj.derived`).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hd_driver::selfhost::{Front, Ported};
use hd_stages::Program;
use hd_stages::host_abi::HostAbi;

use crate::disk;
use crate::node::exit_unusable;
use crate::report::Reporter;

/// Selects the front stage and those `HD_SELFHOST` names, building any whose
/// image is missing.
pub(crate) fn install() -> Result<(), String> {
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| TEXTS.lex(text),
        highlight: |line| TEXTS.highlight(line),
    });
    let value = std::env::var_os("HD_SELFHOST").unwrap_or_default();
    let value = value.to_string_lossy();
    let mut stages: Vec<Ported> = Vec::new();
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
    let (front, path) = module_image(Program::Front, hd_stages::FRONT)?;
    let mut images: Vec<(Program, PathBuf)> = vec![(Program::Front, path)];
    let mut keys = Vec::new();
    for stage in stages {
        let program = match stage {
            Ported::Check => {
                keys.push((stage, front));
                continue;
            }
            Ported::Opt => Program::Opt,
            Ported::Emit => Program::Emit,
        };
        if images.len() == 1 {
            // It resolves the programs that this `hd` builds.
            let first = runner(&[(Program::Front, &images[0].1)], exit_unusable)?;
            hd_driver::selfhost::install_first(first, front)?;
        }
        let (key, path) = image(program)?;
        images.push((program, path));
        keys.push((stage, key));
    }
    let paths: Vec<_> = images.iter().map(|(p, path)| (*p, &**path)).collect();
    hd_driver::selfhost::install(runner(&paths, exit_unusable)?, front, &keys)
}

/// The runner of `images`, each a program and its image's path.
fn runner(images: &[(Program, &Path)], unusable: fn(&str)) -> Result<Runner, String> {
    let dir = keep(crate::engine::keep_stage_host)?;
    crate::engine::stage_runner(images, &dir, unusable)
}

/// Starts the formatter.
pub(crate) fn start_formatter() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Format, hd_stages::FMT)
}

/// Starts the linter.
pub(crate) fn start_linter() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Lint, hd_stages::LINT)
}

/// Starts the program that words a command's report. Without a Node to run
/// it on the command goes on.
pub(crate) fn start_reporter() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Diag, hd_stages::DIAG, |_| ())
}

/// Starts a tool's `program`, whose module is in the binary (`hd_stages`).
fn start_tool(program: Program, module: &[u8]) -> Result<Box<dyn Front>, String> {
    crate::cache_cap()?;
    load_tool(program, module, exit_unusable)
}

/// cost: one hash of the module, and its image, made once per module.
fn load_tool(
    program: Program,
    module: &[u8],
    unusable: fn(&str),
) -> Result<Box<dyn Front>, String> {
    tool_runner(program, module, unusable)?.tool(program)
}

type Runner = std::sync::Arc<dyn hd_driver::selfhost::StageRunner>;

fn tool_runner(program: Program, module: &[u8], unusable: fn(&str)) -> Result<Runner, String> {
    let (_, path) = module_image(program, module)?;
    runner(&[(program, &path)], unusable)
}

/// Says how this process runs the package stage, whose module is in the
/// binary too. Its answers are kept with the compiled entries.
///
/// cost: one hash of the module, in a command that reads an `hd.toml`; the
/// rest when the stage starts.
pub(crate) fn install_packages() {
    hd_deps::install(|| hd_deps::Setup {
        start: start_packages,
        key: hd_base::hash128(hd_stages::PACKAGES),
        toolchain: disk::TOOLCHAIN,
        kept: Some(|| Box::new(crate::package_store())),
    });
}

/// Starts the package stage. A command may need two instances, one per cache
/// directory it names, which share the loaded image, and on Node a process.
fn start_packages() -> Result<Box<dyn Front>, String> {
    static RUNNER: std::sync::OnceLock<Result<Runner, String>> = std::sync::OnceLock::new();
    let runner =
        RUNNER.get_or_init(|| tool_runner(Program::Packages, hd_stages::PACKAGES, exit_unusable));
    runner
        .as_ref()
        .map_err(Clone::clone)?
        .tool(Program::Packages)
}

/// Starts the documentation's stage.
pub(crate) fn start_doc() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Doc, hd_stages::DOC)
}

/// Starts the host bindings' generators (`selfhost/src/host_abi`).
pub(crate) fn start_host_abi() -> Result<HostAbi, String> {
    start_tool(Program::HostAbi, hd_stages::HOST_ABI).map(HostAbi::new)
}

/// The lexer of texts outside a file's parse, whose module is in the binary
/// too. The first such text starts it.
static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| start_tool(Program::Lex, hd_stages::LEX));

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

/// The key and path of the image of `wasm`, the module of `program`.
///
/// cost: one hash of the module; its image is made once per module.
fn module_image(program: Program, wasm: &[u8]) -> Result<(hd_base::Hash128, PathBuf), String> {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(crate::engine::stage_image_key()?);
    key.hash(hd_base::hash128(wasm));
    let key = key.finish();
    if let Some(path) = kept_image(program, key) {
        return Ok((key, path));
    }
    // Runs that need it together make it once: each waits for the first,
    // whose lock ends with it. Without a lock each makes its own.
    let first = lock_image(program, key);
    let path = match kept_image(program, key).filter(|_| first.is_some()) {
        Some(path) => path,
        None => publish_image(program, wasm, key)?,
    };
    Ok((key, path))
}

/// The lock of an image that is being made, `None` when the cache takes no
/// file or the system locks none.
fn lock_image(program: Program, key: hd_base::Hash128) -> Option<hd_cache::LockFile> {
    let dir = images_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(image_name(program, key)).with_extension("lock");
    let file = hd_cache::LockFile::from(std::fs::File::create(path).ok()?);
    file.lock().is_ok().then_some(file)
}

/// Below the compiled cache, so `hd clean --cache` removes the images with
/// the rest of what `hd` compiled (`cli.clean.cache.compiled`).
fn images_dir() -> PathBuf {
    crate::cache_dir().join("stages")
}

/// The folder this command keeps images in when the cache takes no file.
/// [`OwnImages`] removes it.
static OWN: Mutex<Option<PathBuf>> = Mutex::new(None);

fn own() -> MutexGuard<'static, Option<PathBuf>> {
    OWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes the command's own folder of images, if it made one, when the
/// command ends.
pub(crate) struct OwnImages;

impl Drop for OwnImages {
    fn drop(&mut self) {
        if let Some(dir) = own().take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Has `write` put a file in the cache's folder of images, or when it cannot,
/// in the command's own, and gives the folder that took it. The command warns
/// once, as it does when it cannot store a compiled entry.
///
/// cost: a cache that takes no file costs one failed write per image, and
/// each command makes its images again.
fn keep(write: impl Fn(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let shared = images_dir();
    let Err(why) = write(&shared) else {
        return Ok(shared);
    };
    crate::warn_cache_write(&crate::cache_root(), &why);
    let mut own = own();
    let dir = match &*own {
        Some(dir) => dir.clone(),
        None => own.insert(own_folder()?).clone(),
    };
    write(&dir)?;
    Ok(dir)
}

/// A new folder that only this user can open, since `hd` runs the native code
/// it keeps there.
fn own_folder() -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("hd-stages-{}-{nanos}", std::process::id()));
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    // It fails when the folder is there, so no other user made it.
    builder
        .create(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn image_name(program: Program, key: hd_base::Hash128) -> String {
    format!("{}-{:032x}.cwasm", program.name(), key.0)
}

/// Where the image of `program` with key `key` is, if it is made.
fn kept_image(program: Program, key: hd_base::Hash128) -> Option<PathBuf> {
    let name = image_name(program, key);
    [Some(images_dir()), own().clone()]
        .into_iter()
        .flatten()
        .map(|dir| dir.join(&name))
        .find(|path| crate::engine::has_stage_image(path, key))
}

/// Writes the image of `wasm`, the module of `program`, and gives its path.
fn publish_image(program: Program, wasm: &[u8], key: hd_base::Hash128) -> Result<PathBuf, String> {
    let image = crate::engine::stage_image(wasm, key)?;
    let name = image_name(program, key);
    let dir = keep(|dir| {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        crate::publish(&dir.join(&name), &image)
    })?;
    Ok(dir.join(name))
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
    drop(span);
    if let Some(path) = kept_image(program, key) {
        return Ok((key, path));
    }
    let wasm =
        crate::build_stage(&sources, &mut rep).map_err(|_| format!("{} does not build", what()))?;
    Ok((key, publish_image(program, &wasm, key)?))
}

//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names, whose programs are
//! executables of the one `selfhost` package. `syntax` always runs, from the
//! module in the binary (`hd_stages`). `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program; it does `check` too. `check` alone runs `check-stage`,
//! `opt` runs `opt-stage` and `emit` runs `emit-stage`. The package's other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by this `hd`'s Rust stages, and kept in `<cache>/selfhost/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm. When the
//! cache takes no file, the command keeps its images in a folder of its own
//! ([`keep`]): a cache changes no command's result (`cli.cache.obj.derived`).
//!
//! A build that leaves the Rust implementation of a stage out
//! (`Ported::alone`) always runs the ported one. The syntax stage is one, and
//! it parses the programs of the others, which this `hd` builds as above
//! (`hd_driver::selfhost::install_first`). A build without the Rust resolver
//! can build none of them: each module comes from another `hd`, at
//! [`built_module`], and only the native image is made here and cached. Wasm,
//! not a native image, so the `hd` that built it need not have this one's
//! Wasmtime.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hd_driver::selfhost::{Front, Ported};
use hd_stages::Program;
use hd_stages::host_abi::HostAbi;

use crate::disk;
use crate::node::exit_unusable;
use crate::report::Reporter;

/// Selects the stages `HD_SELFHOST` names, and those this build has no
/// Rust implementation of, building any whose image is missing. Nothing
/// when there are none.
pub(crate) fn install() -> Result<(), String> {
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| TEXTS.lex(text),
        highlight: |line| TEXTS.highlight(line),
    });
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
    // The programs this build compiles need its parser, which is one of them.
    if !Ported::Resolve.alone()
        && stages
            .iter()
            .any(|s| program_of(*s, &stages) != Program::Syntax)
    {
        let (key, path) = module_image(Program::Syntax, hd_stages::SYNTAX)?;
        let runner = runner(&[(Program::Syntax, &path)], exit_unusable)?;
        hd_driver::selfhost::install_first(runner, key)?;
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
            let (key, path) = if program == Program::Syntax {
                module_image(program, hd_stages::SYNTAX)?
            } else if Ported::Resolve.alone() {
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
    hd_driver::selfhost::install(runner(&paths, exit_unusable)?, &keys)
}

/// The runner of `images`, each a program and its image's path.
fn runner(
    images: &[(Program, &Path)],
    unusable: fn(&str),
) -> Result<std::sync::Arc<dyn hd_driver::selfhost::StageRunner>, String> {
    let dir = keep(crate::engine::keep_stage_host)?;
    crate::engine::stage_runner(images, &dir, unusable)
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
    let (_, path) = module_image(program, module)?;
    runner(&[(program, &path)], unusable)?.tool(program)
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
    let path = match kept_image(program, key) {
        Some(path) => path,
        None => publish_image(program, wasm, key)?,
    };
    Ok((key, path))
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
    let root = crate::cache_root();
    let shared = root.join("selfhost");
    let Err(why) = write(&shared) else {
        return Ok(shared);
    };
    crate::warn_cache_write(&root, &why);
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
    [Some(crate::cache_root().join("selfhost")), own().clone()]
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

//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names, whose programs are
//! executables of the one `selfhost` package. `syntax` and `opt` always run,
//! from the modules in the binary (`hd_stages`). `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program; it does `check` too. `check` alone runs `check-stage`
//! and `emit` runs `emit-stage`. The package's other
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
//! (`Ported::alone`) always runs the ported one. The syntax stage and the
//! optimizer's are two, and they work on the programs of the others, which
//! this `hd` builds as above
//! (`hd_driver::selfhost::install_first`). A build without the Rust resolver
//! can build none of them: each module comes from another `hd`, at
//! [`built_module`], and only the native image is made here and cached. Wasm,
//! not a native image, so the `hd` that built it need not have this one's
//! Wasmtime.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{Front, Ported};
use hd_stages::host_abi::HostAbi;
use hd_stages::{Program, StageRunner};
use hd_syntax::columns::Syntax;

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
            .any(|s| !matches!(program_of(*s, &stages), Program::Syntax | Program::Opt))
    {
        let (syntax, path) = module_image(Program::Syntax, hd_stages::SYNTAX)?;
        let runner =
            crate::engine::stage_runner(&[(Program::Syntax, &path)], beside(&path), exit_unusable)?;
        let keys = [
            (Ported::Syntax, syntax),
            (Ported::Opt, module_key(hd_stages::OPT)?),
        ];
        hd_driver::selfhost::install_first(OptWhenAsked::over(runner), &keys)?;
    }
    // Each program is built once, whichever of its stages are selected.
    let mut images: Vec<(Program, hd_base::Hash128, PathBuf)> = Vec::new();
    let mut keys = Vec::new();
    for stage in &stages {
        if *stage == Ported::Opt {
            keys.push((*stage, module_key(hd_stages::OPT)?));
            continue;
        }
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
    let runner = crate::engine::stage_runner(&paths, beside(paths[0].1), exit_unusable)?;
    hd_driver::selfhost::install(OptWhenAsked::over(runner), &keys)
}

/// A runner of the other stages that loads the optimizer's stage when a
/// build first asks for it: a command that builds nothing (`hd check`)
/// neither compiles nor maps its image.
struct OptWhenAsked {
    others: Arc<dyn StageRunner>,
    opt: OnceLock<Result<Arc<dyn StageRunner>, String>>,
}

impl OptWhenAsked {
    fn over(others: Arc<dyn StageRunner>) -> Arc<dyn StageRunner> {
        Arc::new(OptWhenAsked {
            others,
            opt: OnceLock::new(),
        })
    }
}

impl StageRunner for OptWhenAsked {
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        self.others.syntax(source)
    }

    fn emit(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        self.others.emit(request)
    }

    fn front(&self) -> Result<Box<dyn Front>, String> {
        self.others.front()
    }

    fn check(&self) -> Result<Box<dyn Front>, String> {
        self.others.check()
    }

    /// cost: the first call of a process maps the image, which the first
    /// process to need this `hd`'s stage compiles.
    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let runner = self.opt.get_or_init(|| {
            let (_, path) = module_image(Program::Opt, hd_stages::OPT)?;
            crate::engine::stage_runner(&[(Program::Opt, &path)], beside(&path), exit_unusable)
        });
        runner.as_ref().map_err(Clone::clone)?.opt(settings)
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        self.others.tool(program)
    }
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

/// Starts the program that words a command's report. An error of the cache is
/// one of the errors it words, so without a place to keep its image it runs
/// from memory, and without a Node to run it on the command goes on.
pub(crate) fn start_reporter() -> Result<Box<dyn Front>, String> {
    let module = hd_stages::DIAG;
    load_tool(Program::Diag, module, |_| ())
        .or_else(|why| crate::engine::tool_in_memory(Program::Diag, module).map_err(|_| why))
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
    crate::engine::stage_runner(&[(program, &path)], beside(&path), unusable)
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

/// The lexer of texts outside a file's parse, whose module is in the binary
/// too. The first such text starts it.
static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| start_tool(Program::Lex, hd_stages::LEX));

/// Starts the documentation's stage.
pub(crate) fn start_doc() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Doc, hd_stages::DOC)
}

/// Starts the host bindings' generators (`selfhost/src/host_abi`).
pub(crate) fn start_host_abi() -> Result<HostAbi, String> {
    start_tool(Program::HostAbi, hd_stages::HOST_ABI).map(HostAbi::new)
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

/// The key of the image of the module `wasm`. cost: one hash of it.
fn module_key(wasm: &[u8]) -> Result<hd_base::Hash128, String> {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(crate::engine::stage_image_key()?);
    key.hash(hd_base::hash128(wasm));
    Ok(key.finish())
}

/// The key and path of the image of `wasm`, the module of `program`.
///
/// cost: one hash of the module; its image is made once per module.
fn module_image(program: Program, wasm: &[u8]) -> Result<(hd_base::Hash128, PathBuf), String> {
    let key = module_key(wasm)?;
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
        .map(hd_cache::LockFile::from)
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

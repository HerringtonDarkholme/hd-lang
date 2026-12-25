//! `HD_SELFHOST` (#3389): the ported compiler stages this `hd` runs in
//! place of its Rust ones (`hd_driver::selfhost`).
//!
//! `HD_SELFHOST` is a comma list of stage names, whose programs are
//! executables of the one `selfhost` package. `syntax` runs `syntax-stage` in
//! place of the embedded one. `resolve` runs
//! `front-stage`, which holds the parser too, so `syntax,resolve` runs
//! that one program; it does `check` too. `check` alone runs `check-stage`,
//! `opt` runs `opt-stage`, and `code` runs `code-stage`, again in place of
//! the embedded one. The package's other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by this `hd`'s own stages, and kept in `<cache>/native/stages/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm. When the
//! cache takes no file, the command keeps its images in a folder of its own
//! ([`keep`]): a cache changes no command's result (`cli.cache.obj.derived`).
//!
//! A build always runs the ported stages it has no Rust implementation of
//! (`Ported::alone`). The modules of the syntax and the code stage are
//! in the binary (`hd_stages`, built by the last release), and only their native
//! images are made here and cached: Wasm, not a native image, so the `hd`
//! that built them need not have this one's Wasmtime. A program's first call
//! makes its image, so a command that links nothing never waits for the code
//! stage's. They run first, and
//! build the programs of the stages `HD_SELFHOST` names
//! (`hd_driver::selfhost::install_first`). A build whose resolver is the
//! ported one alone holds no program of it, so it can build none before that
//! one runs: each program it does not hold comes from another `hd`, at
//! [`built_module`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_driver::selfhost::{Front, Ported, StageRunner};
use hd_stages::Program;
use hd_stages::host_abi::HostAbi;

use crate::disk;
use crate::node::exit_unusable;
use crate::report::Reporter;

/// Selects the stages this build has no Rust implementation of, and then
/// those `HD_SELFHOST` names, building any whose image is missing. The
/// first build the others' programs.
pub(crate) fn install() -> Result<(), String> {
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| TEXTS.lex(text),
        highlight: |line| TEXTS.highlight(line),
    });
    let value = std::env::var_os("HD_SELFHOST").unwrap_or_default();
    let value = value.to_string_lossy();
    let mut named = Vec::new();
    for name in value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Some(stage) = Ported::from_name(name) else {
            let known: Vec<&str> = Ported::ALL.iter().map(|p| p.name()).collect();
            return Err(format!(
                "HD_SELFHOST names `{name}`, which is no ported stage; the stages are: {}",
                known.join(", ")
            ));
        };
        if !named.contains(&stage) {
            named.push(stage);
        }
    }
    let alone: Vec<Ported> = Ported::ALL.into_iter().filter(|s| s.alone()).collect();
    // Whether this `hd` holds every stage it cannot do without, so that it
    // can build a program.
    let whole = (alone.iter()).all(|s| program_of(*s, &alone).embedded().is_some());
    if whole {
        let (runner, keys) = load(&alone, given_image)?;
        hd_driver::selfhost::install_first(runner, &keys)?;
        if named.is_empty() {
            return Ok(());
        }
    }
    let mut stages = alone;
    for stage in &named {
        if !stages.contains(stage) {
            stages.push(*stage);
        }
    }
    let programs: Vec<Program> = named.iter().map(|s| program_of(*s, &stages)).collect();
    let (runner, keys) = load(&stages, |program| {
        if whole && programs.contains(&program) {
            image(program)
        } else {
            given_image(program)
        }
    })?;
    hd_driver::selfhost::install(runner, &keys)
}

/// A program's machine code, or, on Node, its module.
pub(crate) struct Image {
    key: hd_base::Hash128,
    path: PathBuf,
    /// The module of an image that [`Self::file`] makes when it is missing.
    module: Option<&'static [u8]>,
}

impl Image {
    /// The image's file, made now if this `hd` holds its module and the cache
    /// does not hold the image.
    ///
    /// cost: one look at the file; the native compile, about 4 CPU seconds
    /// for the code stage, runs once per module and cache.
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        match self.module {
            Some(module) => published(module, self.key, &self.path),
            None => Ok(self.path.clone()),
        }
    }
}

/// What runs `stages`, whose programs' images `image_of` finds, and each
/// stage's key. Each program is found once, whichever of its stages are
/// selected.
#[allow(clippy::type_complexity)]
fn load(
    stages: &[Ported],
    image_of: impl Fn(Program) -> Result<Image, String>,
) -> Result<(Arc<dyn StageRunner>, Vec<(Ported, hd_base::Hash128)>), String> {
    let mut images: Vec<(Program, Image)> = Vec::new();
    let mut keys = Vec::new();
    for stage in stages {
        let program = program_of(*stage, stages);
        let known = images.iter().find(|(p, _)| *p == program);
        let key = if let Some((_, image)) = known {
            image.key
        } else {
            let image = image_of(program)?;
            let key = image.key;
            images.push((program, image));
            key
        };
        keys.push((*stage, key));
    }
    let runner = crate::engine::stage_runner(images, exit_unusable)?;
    Ok((runner, keys))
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
        Ported::Code => Program::Code,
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
fn start_tool(program: Program, module: &'static [u8]) -> Result<Box<dyn Front>, String> {
    crate::cache_cap()?;
    load_tool(program, module, exit_unusable)
}

/// cost: one hash of the module, and its image, made once per module.
fn load_tool(
    program: Program,
    module: &'static [u8],
    unusable: fn(&str),
) -> Result<Box<dyn Front>, String> {
    tool_runner(program, module, unusable)?.tool(program)
}

type Runner = Arc<dyn StageRunner>;

fn tool_runner(
    program: Program,
    module: &'static [u8],
    unusable: fn(&str),
) -> Result<Runner, String> {
    crate::engine::stage_runner(vec![(program, embedded_image(program, module)?)], unusable)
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

/// Where another `hd` puts the module of `program`, by the command
/// [`given_image`]'s errors name.
fn built_module(dir: &Path, program: Program) -> PathBuf {
    dir.join(format!("build/release/files/{}_stage.wasm", program.name()))
}

/// The native image of the module of `program` that this `hd` holds, or
/// another built. A module older than a source of the package is refused.
///
/// cost: one stat of each file and folder of the package's `src`, and one
/// read and hash of the module; the native compile runs once per module.
fn given_image(program: Program) -> Result<Image, String> {
    if let Some(module) = program.embedded() {
        return embedded_image(program, module);
    }
    let dir = package_dir();
    let dir = hd_base::path::canonicalize(&dir).unwrap_or(dir);
    let name = program.name();
    let module = built_module(&dir, program);
    let refuse = |why: String| {
        format!(
            "this hd is built without the Rust resolver, so it cannot build its `{name}` stage, and {}: {why}; in {}, run another hd: `hd build --release --engine {} --format wasm src/bin/{name}_stage.hd`",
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
    let image = image_at(program, &wasm)?;
    let path = published(&wasm, image.key, &image.path)?;
    Ok(Image { path, ..image })
}

/// The image of the module of `program` that this `hd` holds, which its
/// first use makes.
fn embedded_image(program: Program, module: &'static [u8]) -> Result<Image, String> {
    let image = image_at(program, module)?;
    Ok(Image {
        module: Some(module),
        ..image
    })
}

/// Where the image of `wasm`, the module of `program`, is or goes.
///
/// cost: one hash of the module.
fn image_at(program: Program, wasm: &[u8]) -> Result<Image, String> {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(crate::engine::stage_image_key()?);
    key.hash(hd_base::hash128(wasm));
    let key = key.finish();
    let path = image_path(program, key);
    Ok(Image {
        key,
        path,
        module: None,
    })
}

/// The file of the image of `wasm`, of key `key`: `path`, or a file of this
/// process alone when that cannot be written. Made now when there is none.
fn published(wasm: &[u8], key: hd_base::Hash128, path: &Path) -> Result<PathBuf, String> {
    if let Some(kept) = kept_image(key, path) {
        return Ok(kept);
    }
    // Runs that need it together make it once: each waits for the first,
    // whose lock ends with it. Without a lock each makes its own.
    let first = path
        .parent()
        .and_then(|dir| std::fs::create_dir_all(dir).ok())
        .and_then(|()| std::fs::File::create(path.with_extension("lock")).ok())
        .map(hd_cache::LockFile::from)
        .filter(|file| file.lock().is_ok());
    if first.is_some() && crate::engine::has_stage_image(path, key) {
        return Ok(path.to_owned());
    }
    let image = crate::engine::stage_image(wasm, key)?;
    let name = path.file_name().unwrap_or_default();
    let dir = keep(|dir| {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        crate::publish(&dir.join(name), &image)
    })?;
    Ok(dir.join(name))
}

/// The image of key `key` that `path` in the cache holds, or this process's
/// own folder.
fn kept_image(key: hd_base::Hash128, path: &Path) -> Option<PathBuf> {
    let own = UNCACHED.get().and_then(Option::as_ref);
    std::iter::once(path.to_owned())
        .chain(own.map(|dir| dir.join(path.file_name().unwrap_or_default())))
        .find(|path| crate::engine::has_stage_image(path, key))
}

/// Has `write` put a file in the cache's folder of images, or when it cannot,
/// in this process's own, and gives the folder that took it. The command
/// warns once, as it does when it cannot store a compiled entry
/// (`crates/hd_cache/DESIGN.md` §5.4).
///
/// cost: a cache that takes no file costs one failed write per image, and
/// each command makes its images again.
pub(crate) fn keep(write: impl Fn(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let shared = images_dir();
    let Err(why) = write(&shared) else {
        return Ok(shared);
    };
    crate::warn_cache_write(&crate::cache_root(), &why);
    let own = uncached_images().ok_or(why)?;
    write(own)?;
    Ok(own.to_owned())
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
            let make = std::fs::DirBuilder::new();
            #[cfg(unix)]
            let make = {
                let mut make = make;
                std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
                make
            };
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

/// Below the cache's native code, which `hd clean --cache` removes
/// (`cli.clean.cache.owned-entries`).
fn images_dir() -> PathBuf {
    crate::cache_root().join("native").join("stages")
}

fn image_path(program: Program, key: hd_base::Hash128) -> PathBuf {
    images_dir().join(format!("{}-{:032x}.cwasm", program.name(), key.0))
}

/// `program`'s release image, built now when the cache has none of its key.
///
/// cost: a warm call loads the stage package's manifest and stamps and
/// hashes its key, O(its files); a cold one builds it, once per key.
fn image(program: Program) -> Result<Image, String> {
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
    let path = if let Some(path) = kept_image(key, &path) {
        path
    } else {
        let wasm = crate::build_stage(&sources, &mut rep)
            .map_err(|_| format!("{} does not build", what()))?;
        published(&wasm, key, &path)?
    };
    Ok(Image {
        key,
        path,
        module: None,
    })
}

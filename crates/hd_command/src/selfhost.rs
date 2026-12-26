//! The compiler's stages that are written in hd (#3389), as this `hd` runs
//! them (`hd_driver::selfhost`).
//!
//! The front stage, the parser, the resolver and the checker, and the code
//! stage, the emitter and the linker, always run. Their modules are in the binary
//! (`hd_stages`, built by the last release), and only their native images are
//! made here and cached: Wasm, not a native image, so the `hd` that built them
//! need not have this one's Wasmtime. A program's first call makes its image,
//! so a command that links nothing never waits for the code stage's.
//!
//! `HD_SELFHOST` is a comma list of stage names. `opt` runs `opt-stage` in
//! place of the Rust one;
//! `code` runs `code-stage` in place of the embedded one. The last two are
//! executables of the one `selfhost` package, whose other
//! executables print the views the equivalence harness compares or replay
//! recorded inputs. The package ships beside `hd` as std does:
//! `HD_SELFHOST_PATH`, else `selfhost/` beside a shipped executable, else
//! the checkout's. A program's release image is built
//! once, by this `hd`'s own stages (`hd_driver::selfhost::install_first`), and
//! kept in `<cache>/native/stages/` under
//! the key of the build's inputs (its sources, std and this compiler,
//! `hd_driver::result_key`), the key `hd build --release` keeps its
//! `.cwasm` under. A warm run reads the sources' stamps and maps the
//! image; it compiles nothing. An `hd` without Wasmtime runs the stages in
//! a Node process (`hd_stages::node`), and its image is the Wasm. When the
//! cache takes no file, the command keeps its images in a folder of its own
//! ([`keep`]): a cache changes no command's result (`cli.cache.obj.derived`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_driver::selfhost::{Front, Ported, StageRunner};
use hd_stages::Program;
use hd_stages::host_abi::HostAbi;

use crate::disk;
use crate::node::exit_unusable;
use crate::report::Reporter;

/// The stages beside the front that have no Rust implementation, so every
/// build of a program runs them.
const ALWAYS: [Ported; 2] = [Ported::Opt, Ported::Code];

/// Selects the embedded stages, and then those `HD_SELFHOST` names, building
/// any whose image is missing. The embedded ones build the others' programs.
pub(crate) fn install() -> Result<(), String> {
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| TEXTS.lex(text),
        modules: |job, ask| TEXTS.modules(job, ask),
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
    let first = load(&ALWAYS, given_image)?;
    hd_driver::selfhost::install_first(first.runner, first.front, &first.keys)?;
    if named.is_empty() {
        return Ok(());
    }
    let mut stages = ALWAYS.to_vec();
    for stage in &named {
        if !stages.contains(stage) {
            stages.push(*stage);
        }
    }
    let selected = load(&stages, |program| {
        if named.iter().any(|s| program_of(*s) == program) {
            image(program)
        } else {
            given_image(program)
        }
    })?;
    hd_driver::selfhost::install(selected.runner, selected.front, &selected.keys)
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

/// What runs the front stage and those selected beside it, and their keys.
struct Loaded {
    runner: Runner,
    front: hd_base::Hash128,
    keys: Vec<(Ported, hd_base::Hash128)>,
}

/// What runs the front stage and `stages`, whose programs' images `image_of`
/// finds, each once.
fn load(
    stages: &[Ported],
    image_of: impl Fn(Program) -> Result<Image, String>,
) -> Result<Loaded, String> {
    let resolver = image_of(Program::Front)?;
    let front = resolver.key;
    let mut images = vec![(Program::Front, resolver)];
    let mut keys = Vec::new();
    for stage in stages {
        let program = program_of(*stage);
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
    Ok(Loaded {
        runner: crate::engine::stage_runner(images, exit_unusable)?,
        front,
        keys,
    })
}

/// The program that runs `stage`.
fn program_of(stage: Ported) -> Program {
    match stage {
        Ported::Opt => Program::Opt,
        Ported::Code => Program::Code,
    }
}

/// Starts the formatter.
pub(crate) fn start_formatter() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Format, hd_stages::FMT)
}

/// Starts the language server's and the REPL's program.
pub(crate) fn start_editor() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Lsp, hd_stages::LSP)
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
        target: crate::node::TARGET_TRIPLE,
        download: DOWNLOAD,
        kept: Some(|| Box::new(crate::package_store())),
    });
}

/// How the package stage gets release assets, which only a Wasmtime run
/// loads.
#[cfg(feature = "wasmtime")]
const DOWNLOAD: Option<hd_deps::stage::Download> = Some(|url, output| {
    #[cfg(feature = "testing")]
    if let Ok(base) = std::env::var("HD_TEST_NATIVE_RELEASE_BASE") {
        let path = url.trim_start_matches("https://github.com/");
        let url = format!("{}/{path}", base.trim_end_matches('/'));
        return hd_run_wasmtime::release_asset::download(&url, output);
    }
    hd_run_wasmtime::release_asset::download(url, output)
});
#[cfg(not(feature = "wasmtime"))]
const DOWNLOAD: Option<hd_deps::stage::Download> = None;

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

/// It, for the documentation of source files (`hd_stages::examples`).
pub(crate) fn texts() -> &'static hd_stages::Texts {
    &TEXTS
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

/// The image of `program`: of the module this `hd` holds, or, for one it
/// does not, of the package's.
fn given_image(program: Program) -> Result<Image, String> {
    match program.embedded() {
        Some(module) => embedded_image(program, module),
        None => image(program),
    }
}

/// The image of `module`, that of `program` in this `hd`, which its first use
/// makes.
///
/// cost: one hash of the module.
fn embedded_image(program: Program, module: &'static [u8]) -> Result<Image, String> {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(crate::engine::stage_image_key()?);
    key.hash(hd_base::hash128(module));
    let key = key.finish();
    Ok(Image {
        key,
        path: image_path(program, key),
        module: Some(module),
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
    let sources = disk::load_package(&dir).map_err(|e| format!("{}: {e}", what()))?;
    let executable = format!("{name}-stage");
    let Some(entry) = (sources.executables.iter())
        .find(|e| e.name == executable)
        .map(|e| e.file.clone())
    else {
        return Err(format!("{} has no executable `{executable}`", what()));
    };
    let mut sources = sources.with_entry(&entry);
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

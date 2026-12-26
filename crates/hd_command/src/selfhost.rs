//! The compiler's stages that are written in hd (#3389), as this `hd` runs
//! them (`hd_driver::selfhost`).
//!
//! The front stage, the parser, the resolver and the checker, and the code
//! stage, the emitter and the linker, always run. Their modules are in the binary
//! (`hd_stages`, built by the last release), and only their native images are
//! made here and cached: Wasm, not a native image, so the `hd` that built them
//! need not have this one's Wasmtime. A release holds those images too, in
//! `lib/stages/` beside `hd` ([`ship`]), as rustc and Go ship a compiler that is
//! ready to run. Without them, as after a `cargo install`, a program's first
//! call makes its image, so a command that links nothing never waits for the
//! code stage's.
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
//! An image that no `hd` has used for five days goes when one is made
//! ([`remove_unused`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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
    /// The module of an image that [`Self::file`] makes when it is missing,
    /// and how.
    module: Option<(&'static [u8], Make)>,
}

/// Makes the image of a module, of a key.
type Make = fn(&[u8], hd_base::Hash128) -> Result<Vec<u8>, String>;

impl Image {
    /// The image's file, made now if this `hd` holds its module and the cache
    /// does not hold the image.
    ///
    /// cost: one look at the release's file, and one at the cache's where that
    /// is missing; the native compile, about 4 CPU seconds for the code stage,
    /// runs once per module and cache, and never where a release holds the
    /// image.
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        match self.module {
            Some((module, make)) => {
                if let Some(shipped) = shipped(shipped_dir().as_deref(), self.key, &self.path) {
                    return Ok(shipped);
                }
                published(module, make, self.key, &self.path)
            }
            None => Ok(self.path.clone()),
        }
    }

    /// Whether its module is in this `hd`, and no build of the package made it.
    #[cfg(feature = "wasmtime")]
    pub(crate) fn held(&self) -> bool {
        self.module.is_some()
    }
}

/// Where a release keeps the images of the programs that `hd` holds.
fn shipped_dir() -> Option<PathBuf> {
    beside("lib/stages")
}

/// What a shipped `hd` has as `name` in its own folder; none for a build of a
/// checkout.
fn beside(name: &str) -> Option<PathBuf> {
    cfg!(all(feature = "dist", not(debug_assertions), not(test)))
        .then(|| std::env::current_exe().ok())
        .flatten()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
}

/// The image of key `key` that the release's folder `dir` holds under the
/// name that `path` has in the cache. One that this machine cannot run has
/// another key (`hd_run_wasmtime::stage_key`), so it is not found.
fn shipped(dir: Option<&Path>, key: hd_base::Hash128, path: &Path) -> Option<PathBuf> {
    let file = dir?.join(path.file_name()?);
    crate::engine::has_stage_image(&file, key).then_some(file)
}

/// The programs that a command may run: all but those for tests.
#[cfg(feature = "wasmtime")]
const RUN: [Program; 11] = [
    Program::Code,
    Program::Diag,
    Program::Doc,
    Program::Front,
    Program::Hd,
    Program::HostAbi,
    Program::Lex,
    Program::Lint,
    Program::Lsp,
    Program::Opt,
    Program::Packages,
];

/// `hd --stage-images DIR`: writes the image of each program of [`RUN`] that
/// this `hd` does not hold as its own machine code to the folder `dir`, for a
/// release to hold as `lib/stages/`. A build that is not optimized holds none.
///
/// cost: a native compile of each module, on `cli.jobs` threads, about 5 CPU
/// seconds.
#[cfg(feature = "wasmtime")]
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for program in RUN {
        if hd_stages_wasmtime::holds(program) {
            continue;
        }
        let name = program.name();
        let module = (program.embedded()).ok_or_else(|| format!("this hd has no `{name}`"))?;
        let image = match program {
            Program::Hd => own_image()?,
            _ => embedded_image(program, module)?,
        };
        let (Some((module, make)), Some(file)) = (image.module, image.path.file_name()) else {
            return Err(format!("the image of `{name}` has no module"));
        };
        crate::publish(&dir.join(file), &make(module, image.key)?)?;
    }
    Ok(())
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
    let url = url.strip_prefix(crate::launcher::RELEASES).map_or_else(
        || url.to_owned(),
        |path| format!("{}{path}", crate::launcher::releases()),
    );
    hd_run_wasmtime::release_asset::download(&url, output)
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
        .or_else(|| beside("selfhost"))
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
    let engine = crate::engine::stage_image_key()?;
    Ok(image_by(
        program,
        module,
        engine,
        crate::engine::stage_image,
    ))
}

/// The image that `make` makes of `module`, on the engine of key `engine`.
fn image_by(
    program: Program,
    module: &'static [u8],
    engine: hd_base::Hash128,
    make: Make,
) -> Image {
    let mut key = hd_base::StableHasher::new("selfhost-given-stage-v1");
    key.hash(engine);
    key.hash(hd_base::hash128(module));
    let key = key.finish();
    Image {
        key,
        path: image_path(program, key),
        module: Some((module, make)),
    }
}

/// Whether this process writes no image in the cache ([`keep_apart`]).
static APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Has this process keep the images that it makes for itself alone, before it
/// runs a command that empties the cache: they would be there again after it
/// (`cli.clean.cache.output`).
pub(crate) fn keep_apart() {
    APART.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn apart() -> bool {
    APART.load(std::sync::atomic::Ordering::Relaxed)
}

/// The file of the program `hd`'s image, which its first use makes.
///
/// cost: one hash of the module; the native compile once per module and
/// cache, or none in a release. [`keep_apart`], a copy of the cache's image,
/// since Windows removes no file that runs, or the compile when there is none.
#[cfg(feature = "wasmtime")]
pub(crate) fn program_image() -> Result<PathBuf, String> {
    let path = own_image()?.file()?;
    let cached = apart() && path.starts_with(images_dir());
    let Some(own) = cached.then(uncached_images).flatten() else {
        return Ok(path);
    };
    let copy = own.join(path.file_name().unwrap_or_default());
    std::fs::copy(&path, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    Ok(copy)
}

/// The image of the program `hd`.
#[cfg(feature = "wasmtime")]
fn own_image() -> Result<Image, String> {
    let engine = crate::engine::program_key()?;
    let make = crate::engine::program_image;
    Ok(image_by(Program::Hd, hd_stages::HD, engine, make))
}

/// The JavaScript glue of the program `hd`'s host traits, which the images'
/// folder keeps: a program writes it.
#[cfg(not(feature = "wasmtime"))]
pub(crate) fn program_glue() -> Result<String, String> {
    let mut key = hd_base::StableHasher::new("selfhost-glue-v1");
    key.hash(hd_base::hash128(hd_stages::HD));
    key.hash(hd_base::hash128(hd_stages::HOST_ABI));
    let name = format!("{}-{:032x}.mjs", Program::Hd.name(), key.finish().0);
    let path = images_dir().join(&name);
    if let Ok(glue) = std::fs::read_to_string(&path) {
        mark_used(&path);
        return Ok(glue);
    }
    let artifacts = hd_driver::host_artifacts(hd_stages::HD)?;
    let artifacts = artifacts.ok_or("the program `hd` has no host trait")?;
    let glue = crate::host_text::javascript(&artifacts)?;
    keep(|dir| {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        crate::publish(&dir.join(&name), glue.as_bytes())
    })?;
    Ok(glue)
}

/// The file of the image of `wasm`, of key `key`: `path`, or a file of this
/// process alone when that cannot be written. `make` makes it now when there
/// is none, and then the old ones of its folder go ([`remove_unused`]).
fn published(
    wasm: &[u8],
    make: Make,
    key: hd_base::Hash128,
    path: &Path,
) -> Result<PathBuf, String> {
    if let Some(kept) = kept_image(key, path) {
        return Ok(kept);
    }
    // Runs that need it together make it once: each waits for the first,
    // whose lock ends with it. Without a lock each makes its own.
    let first = path
        .parent()
        .filter(|_| !apart())
        .and_then(|dir| std::fs::create_dir_all(dir).ok())
        .and_then(|()| std::fs::File::create(path.with_extension("lock")).ok())
        .map(hd_cache::LockFile::from)
        .filter(|file| file.lock().is_ok());
    if first.is_some() && crate::engine::has_stage_image(path, key) {
        return Ok(path.to_owned());
    }
    let image = make(wasm, key)?;
    let name = path.file_name().unwrap_or_default();
    let dir = keep(|dir| {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        crate::publish(&dir.join(name), &image)
    })?;
    remove_unused(&dir);
    Ok(dir.join(name))
}

/// How long an image stays after its last use, and how old the time of that
/// use may be on it: as Go's build cache trims itself, so that a warm run
/// writes nothing.
const KEPT: Duration = Duration::from_hours(5 * 24);
const MARKED: Duration = Duration::from_hours(1);

/// How long ago the file at `path` was last written or marked; `None` when
/// it is not there, or its time is to come.
fn unused_for(path: &Path) -> Option<Duration> {
    path.metadata().ok()?.modified().ok()?.elapsed().ok()
}

/// Gives the image at `path` the time of this use.
///
/// cost: one look at the file, and one write of its time an hour.
fn mark_used(path: &Path) {
    if unused_for(path).is_some_and(|time| time > MARKED)
        && let Ok(file) = std::fs::File::options().append(true).open(path)
    {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// Removes the images and their lock files in `dir` that no `hd` has used for
/// [`KEPT`]: each `hd` and each edit of a stage makes images of its own. One
/// that is in use on Windows stays.
///
/// cost: one look at each file of the folder, when an image is made.
fn remove_unused(dir: &Path) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for path in entries.map(|e| e.path()) {
        let made = path
            .extension()
            .is_some_and(|e| e == "cwasm" || e == "lock" || e == "mjs");
        if made && unused_for(&path).is_some_and(|time| time > KEPT) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The image of key `key` that `path` in the cache holds, or this process's
/// own folder.
fn kept_image(key: hd_base::Hash128, path: &Path) -> Option<PathBuf> {
    let own = UNCACHED.get().and_then(Option::as_ref);
    let kept = std::iter::once(path.to_owned())
        .chain(own.map(|dir| dir.join(path.file_name().unwrap_or_default())))
        .find(|path| crate::engine::has_stage_image(path, key))?;
    mark_used(&kept);
    Some(kept)
}

/// Has `write` put a file in the cache's folder of images, or when it cannot,
/// or may not ([`keep_apart`]), in this process's own, and gives the folder
/// that took it. The command warns once when it cannot, as when it cannot
/// store a compiled entry (`crates/hd_cache/DESIGN.md` §5.4).
///
/// cost: a cache that takes no file costs one failed write per image, and
/// each command makes its images again.
pub(crate) fn keep(write: impl Fn(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let mut why = "no directory for this process alone".to_owned();
    if !apart() {
        let shared = images_dir();
        why = match write(&shared) {
            Ok(()) => return Ok(shared),
            Err(why) => why,
        };
        crate::warn_cache_write(&crate::cache_root(), &why);
    }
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
    let key = crate::built::stage_image_key(&sources)
        .ok_or_else(|| format!("{}: no build key", what()))?;
    let path = image_path(program, key);
    drop(span);
    let path = if let Some(path) = kept_image(key, &path) {
        path
    } else {
        let wasm =
            crate::built::stage(&sources, &mut rep).map_err(|why| format!("{}: {why}", what()))?;
        published(&wasm, crate::engine::stage_image, key, &path)?
    };
    Ok(Image {
        key,
        path,
        module: None,
    })
}

#[cfg(test)]
mod tests {
    use hd_base::SliceSort as _;

    use super::*;

    /// A release's image is run where it is, if it is of the key that this
    /// `hd` and this machine need, and is not marked.
    #[cfg(feature = "wasmtime")]
    #[test]
    fn a_release_holds_images() -> Result<(), String> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-shipped-images");
        let key = |text: &str| hd_base::hash128(text.as_bytes());
        let wasm = b"\0asm\x01\0\0\0";
        let image = hd_run::artifact::encode(vec![1], wasm, key("ours"))?;
        let in_cache = Path::new("/cache/native/stages/hd-1.cwasm");
        assert_eq!(shipped(Some(&dir), key("ours"), in_cache), None);
        std::fs::write(dir.join("hd-1.cwasm"), image).map_err(|e| e.to_string())?;
        let found = shipped(Some(&dir), key("ours"), in_cache);
        assert_eq!(found, Some(dir.join("hd-1.cwasm")));
        assert_eq!(
            shipped(Some(&dir), key("another machine's"), in_cache),
            None
        );
        assert_eq!(shipped(None, key("ours"), in_cache), None);
        Ok(())
    }

    /// Every program that a command may run is in a release, as an image or in
    /// `hd` as its own machine code. None is that only tests or the website's
    /// compiler run.
    #[cfg(feature = "wasmtime")]
    #[test]
    fn a_release_holds_every_programs_image() {
        for (name, _) in hd_stages::ALL {
            let run = RUN.iter().any(|p| p.name() == *name);
            let others = [
                "abi_model",
                "cases",
                "conformance",
                "page",
                "syntax",
                "tir_view",
            ];
            assert!(run != others.contains(name), "{name}");
        }
    }

    /// An image goes five days after its last use, and a use marks it at most
    /// once an hour; other files stay.
    #[test]
    fn an_image_that_nothing_uses_goes() -> std::io::Result<()> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-unused-images");
        let hours_ago = |hours| std::time::SystemTime::now() - Duration::from_hours(hours);
        for (name, hours) in [
            ("old.cwasm", 121),
            ("old.lock", 121),
            ("old.mjs", 121),
            ("used.cwasm", 121),
            ("kept.cwasm", 119),
            ("host.js", 121),
        ] {
            let file = std::fs::File::create(dir.join(name))?;
            file.set_modified(hours_ago(hours))?;
        }
        mark_used(&dir.join("used.cwasm"));
        remove_unused(&dir);
        // cost: the test's own six files.
        let mut left: Vec<_> = std::fs::read_dir(&dir)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Result<_, _>>()?;
        left.sort_stable();
        assert_eq!(left, ["host.js", "kept.cwasm", "used.cwasm"]);

        let recent = hours_ago(0) - Duration::from_mins(59);
        std::fs::File::options()
            .append(true)
            .open(dir.join("used.cwasm"))?
            .set_modified(recent)?;
        mark_used(&dir.join("used.cwasm"));
        assert_eq!(dir.join("used.cwasm").metadata()?.modified()?, recent);
        Ok(())
    }
}

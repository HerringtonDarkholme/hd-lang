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
//! An image is kept in `<cache>/native/stages/` under the key of its module and
//! of the engine. An `hd` without Wasmtime runs the stages in a Node process
//! (`hd_stages::node`), and its image is the Wasm. When the cache takes no
//! file, the command keeps its images in a folder of its own ([`keep`]): a
//! cache changes no command's result (`cli.cache.obj.derived`).
//! An image that no `hd` has used for five days goes when one is made
//! ([`remove_unused`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hd_driver::selfhost::{Front, Ported, StageRunner};
use hd_stages::Program;
#[cfg(not(feature = "wasmtime"))]
use hd_stages::host_abi::HostAbi;

use crate::node::exit_unusable;

/// Has the driver run the stages.
pub(crate) fn install() -> Result<(), String> {
    hd_base::syntax::install_lexer(hd_base::syntax::Lexer {
        modules: |job, ask| TEXTS.modules(job, ask),
        reports: |job, ask| TEXTS.reports(job, ask),
        places: |job, ask| TEXTS.places(job, ask),
    });
    let front = embedded_image(Program::Front, hd_stages::FRONT)?;
    let opt = embedded_image(Program::Opt, hd_stages::OPT)?;
    let code = embedded_image(Program::Code, hd_stages::CODE)?;
    let key = front.key;
    let keys = [(Ported::Opt, opt.key), (Ported::Code, code.key)];
    let images = vec![
        (Program::Front, front),
        (Program::Opt, opt),
        (Program::Code, code),
    ];
    let runner = crate::engine::stage_runner(images, exit_unusable)?;
    hd_driver::selfhost::install(runner, key, &keys)
}

/// A program's machine code, or, on Node, its module.
pub(crate) struct Image {
    key: hd_base::Hash128,
    path: PathBuf,
    module: &'static [u8],
    /// Makes the image of `module`.
    make: Make,
}

/// Makes the image of a module, of a key.
type Make = fn(&[u8], hd_base::Hash128) -> Result<Vec<u8>, String>;

impl Image {
    /// The image's file, made now if the cache does not hold it.
    ///
    /// cost: one look at the release's file, and one at the cache's where that
    /// is missing; the native compile, about 4 CPU seconds for the code stage,
    /// runs once per module and cache, and never where a release holds the
    /// image.
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        let found = |dir: PathBuf| shipped(Some(&dir), self.key, &self.path);
        if let Some(shipped) = shipped_dirs().find_map(found) {
            return Ok(shipped);
        }
        published(self.module, self.make, self.key, &self.path)
    }
}

/// The images that `cargo install hd-lang` made (`crates/hd-lang/build.rs`).
static CARGO_INSTALLED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Names the folder of the images that a `cargo install` build made, before
/// any command runs.
pub fn use_installed_images(dir: &str) {
    let _ = CARGO_INSTALLED.set(PathBuf::from(dir));
}

/// Where a release keeps the images of the programs that `hd` holds, and
/// where `cargo install` put them.
fn shipped_dirs() -> impl Iterator<Item = PathBuf> {
    let cargo = CARGO_INSTALLED.get().cloned();
    beside("lib/stages").into_iter().chain(cargo)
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

/// `hd --stage-images DIR`: writes the image of each program of
/// [`Program::RUN`] that this `hd` does not hold as its own machine code to
/// the folder `dir`, for a release to hold as `lib/stages/`. A build that is
/// not optimized holds none.
///
/// cost: a native compile of each module, on `cli.jobs` threads, about 5 CPU
/// seconds.
#[cfg(feature = "wasmtime")]
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    let images = Program::RUN.into_iter();
    let images = images.filter(|program| !hd_stages_wasmtime::holds(*program));
    hd_stages_wasmtime::write_images(dir, images, crate::default_jobs()).map(|_| ())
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

/// Starts the host bindings' generators (`selfhost/src/host_abi`).
#[cfg(not(feature = "wasmtime"))]
pub(crate) fn start_host_abi() -> Result<HostAbi, String> {
    start_tool(Program::HostAbi, hd_stages::HOST_ABI).map(HostAbi::new)
}

/// Starts the engine of durable runs (`selfhost/src/durable`).
pub(crate) fn start_durable() -> Result<Box<dyn Front>, String> {
    start_tool(Program::Durable, hd_stages::DURABLE)
}

/// The lexer of texts outside a file's parse, whose module is in the binary
/// too. The first such text starts it.
static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| start_tool(Program::Lex, hd_stages::LEX));

/// Starts the stage that keeps the compile cache (`crate::kept`).
pub(crate) fn start_cache() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Cache, hd_stages::CACHE, |_| ())
}

/// The rules of the user's program, whose module is in the binary too. The
/// first access that a grant's entries limit starts them.
static RULES: hd_stages::Rules = hd_stages::Rules::new(|| start_tool(Program::Run, hd_stages::RUN));

/// Has a program that this process runs ask them.
pub(crate) fn install_rules() {
    hd_run::rules::install(|job, ask| RULES.answer(job, ask));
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
    let (key, file) = program.image(engine, module);
    Image {
        key,
        path: images_dir().join(file),
        module,
        make,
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
        let _ = hd_project::deps::cache::remove_tree(dir);
    }
}

/// Below the cache's native code, which `hd clean --cache` removes
/// (`cli.clean.cache.owned-entries`).
fn images_dir() -> PathBuf {
    crate::cache_root().join("native").join("stages")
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
            let run = Program::RUN.iter().any(|p| p.name() == *name);
            let others = [
                "abi_model",
                "cases",
                "conformance",
                "edit",
                "packages",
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

//! The compiler's stages that are written in hd (#3389), as this `hd` runs
//! them (`hd_driver::selfhost`).
//!
//! The front stage, the parser, the resolver and the checker, and the code
//! stage, the emitter and the linker, always run. Their modules are loaded
//! from files (`lib/stages/` beside a shipped binary, `$HD_HOME/stages/<hash>/`
//! for `cargo install`, `HD_STAGES`, or a checkout's `target/stages/`) through
//! [`StageDir`], verified against `hd-stages.manifest`, and only their native
//! images are made here and cached: Wasm, not a native image, so the `hd` that
//! built them need not have this one's engine. A release holds those images
//! too, in `lib/stages/` beside `hd` ([`ship`]), as rustc and Go ship a
//! compiler that is ready to run. Built-in `hd_native` machine code runs only
//! when its compiled digest equals the manifest's. Without shipped images, a
//! program's first call makes its image, so a command that links nothing never
//! waits for the code stage's.
//!
//! An image is kept in `<cache>/native/stages/` under the key of its module and
//! of the engine. An `hd` without the native engine runs the stages in a Node process
//! (`hd_stages::node`), and its image is an immutable hash-named copy of the
//! verified Wasm in that folder, so a concurrent `scripts/build-stages.sh`
//! never swaps the file Node opens at its first job. When the cache takes no
//! file, the command keeps its images in a folder of its own ([`keep`]): a
//! cache changes no command's result (`cli.cache.obj.derived`).
//! An image that no `hd` has used for five days goes when one is made
//! ([`remove_unused`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hd_base::Hash128;
use hd_driver::selfhost::{Front, Ported, StageRunner};
#[cfg(not(feature = "native"))]
use hd_stages::host_abi::HostAbi;
use hd_stages::{Program, StageDir};

use crate::node::exit_unusable;

/// The folder of stages and images that `cargo install hd-lang` installed
/// (`crates/hd-lang/build.rs`).
static CARGO_INSTALLED: OnceLock<PathBuf> = OnceLock::new();

/// Names the folder of stages and images that a `cargo install` build made,
/// before any command runs.
pub fn use_installed_images(dir: &str) {
    let _ = CARGO_INSTALLED.set(PathBuf::from(dir));
}

/// `HD_STAGES`, then `lib/stages` beside a shipped executable, then
/// `cargo install`'s folder, else the checkout's `target/stages`. Only the
/// first that applies is opened: a bad folder is an error, never a fallback.
pub(crate) fn stages() -> Result<&'static StageDir, String> {
    static STAGES: OnceLock<Result<StageDir, String>> = OnceLock::new();
    STAGES
        .get_or_init(|| {
            let found = crate::stdlib::resolve_installed(
                "HD_STAGES",
                "lib/stages",
                CARGO_INSTALLED.get().map(PathBuf::as_path),
                "install a complete hd release or set HD_STAGES",
                "reinstall with `cargo install --force hd-lang`, or set HD_STAGES",
            )?;
            let dev = hd_stages::DEV_STAGES_DIR.map(PathBuf::from);
            let dev_remedy = "in a checkout, run: bash scripts/build-stages.sh (or set HD_STAGES)";
            let (root, remedy, versioned) = match found {
                // A local `cargo build --release -p hd-lang` inside a checkout
                // has no `lib/stages` beside it until packed; use `target/stages`
                // while the binary still lives under `target/`, but refuse once
                // copied away so a standalone `hd` never leaks a checkout path.
                Some((beside, _, true))
                    if CARGO_INSTALLED.get().is_none()
                        && !beside.is_dir()
                        && dev.as_deref().is_some_and(in_checkout_target) =>
                {
                    (dev.unwrap_or(beside), dev_remedy, false)
                }
                Some(found) => found,
                None => (
                    dev.ok_or("no stage directory configured; set HD_STAGES")?,
                    dev_remedy,
                    false,
                ),
            };
            let expected = versioned.then_some(env!("CARGO_PKG_VERSION"));
            StageDir::open(&root, expected, remedy)
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn in_checkout_target(dev_stages: &Path) -> bool {
    let (Ok(exe), Some(target)) = (std::env::current_exe(), dev_stages.parent()) else {
        return false;
    };
    let canon = |p: &Path| hd_base::path::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    canon(&exe).starts_with(canon(target))
}

/// The manifest's xxh3-128 digest of `program`. cost: O(log N) over manifest entries.
pub(crate) fn stage_hash(program: Program) -> Result<Hash128, String> {
    stages()?.hash(program)
}

/// Shared runner installed for the driver & text stages so `driver.native` is
/// compiled and mapped at most once per process.
static DRIVER_RUNNER: OnceLock<Arc<dyn StageRunner>> = OnceLock::new();

/// Has the driver run the stages.
pub(crate) fn install() -> Result<(), String> {
    let dir = stages()?;
    let (key, keys) = (
        dir.hash(Program::Front)?,
        [
            (Ported::Driver, dir.hash(Program::Driver)?),
            (Ported::Opt, dir.hash(Program::Opt)?),
            (Ported::Code, dir.hash(Program::Code)?),
        ],
    );
    let runner = crate::engine::stage_runner(
        &[Program::Driver, Program::Front, Program::Opt, Program::Code],
        exit_unusable,
    )?;
    let _ = DRIVER_RUNNER.set(Arc::clone(&runner));
    hd_driver::selfhost::install(runner, key, &keys)
}

/// A program's machine code, or, on Node, its immutable hash-named `.wasm` copy.
pub(crate) struct Image {
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    pub(crate) hash: Hash128,
    key: Hash128,
    path: PathBuf,
    program: Program,
    /// Makes the image of the verified Wasm module.
    make: Make,
}

/// Makes the image of a module, of a key.
type Make = fn(&[u8], Hash128) -> Result<Vec<u8>, String>;

impl Image {
    /// The image's file, made now if the cache does not hold it.
    ///
    /// cost: one look at the release's file, and one at the cache's where that
    /// is missing; the native compile, about 4 CPU seconds for the code stage,
    /// runs once per module and cache, and never where a release holds the
    /// image. On Node, one verified copy to the hash-named file once per module
    /// and cache.
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        let dir = stages()?;
        if !crate::engine::STAGES_ON_NODE
            && let Some(shipped) = shipped(dir.root(), self.key, &self.path)
        {
            return Ok(shipped);
        }
        published(self.key, &self.path, || {
            (self.make)(&dir.read(self.program)?, self.key)
        })
    }
}

/// The file of the image `name`, of key `key`, that is no stage's: the release's,
/// or the cache's, which `make` makes when there is none. One of another key under
/// that name is not run.
///
/// cost: as [`Image::file`].
#[cfg(all(feature = "native", unix))]
pub(crate) fn image_file(
    key: Hash128,
    name: &str,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let path = images_dir().join(name);
    if let Some(shipped) = shipped(stages()?.root(), key, &path) {
        return Ok(shipped);
    }
    published(key, &path, make)
}

/// The image of key `key` that the release's folder `dir` holds under the
/// name that `path` has in the cache. One that this machine cannot run has
/// another key (`hd_host::stage_key`), so it is not found.
fn shipped(dir: &Path, key: Hash128, path: &Path) -> Option<PathBuf> {
    let file = dir.join(path.file_name()?);
    crate::engine::has_stage_image(&file, key).then_some(file)
}

/// `hd --stage-images DIR`: writes a versioned `hd-stages.manifest` and the
/// `.native` image of each program of [`Program::RUN`] that this `hd` does not
/// hold as its own machine code, for a release to hold as `lib/stages/`.
/// No `.wasm` stage files are shipped: `hd_native` holds the five translated
/// stages and `lib/stages/` holds the `.native` images for the rest, and that of
/// the program that serves host calls ([`ship_served`]).
///
/// cost: a native compile of each module not held by `hd_native`, on
/// `cli.jobs` threads, about 5 CPU seconds, plus writing the manifest and a
/// build of the serving program, 2 CPU seconds.
#[cfg(feature = "native")]
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    let source = stages()?;
    let images = Program::RUN
        .into_iter()
        .filter(|&p| !source.hash(p).is_ok_and(|h| hd_stages_native::holds(p, h)));
    hd_stages_native::write_images(source, dir, images, crate::default_jobs())?;
    source.write_manifest(dir, &Program::RUN, env!("CARGO_PKG_VERSION"))?;
    ship_served(dir)
}

/// `hd --serving-image DIR`: adds to the release's folder `dir`, which has the
/// stages' images, that of the program that serves host calls
/// (`engine/served.rs`), made by those stages and with this `hd`'s std.
///
/// cost: one build of a small program, 2 CPU seconds, or one look at the file.
#[cfg(feature = "native")]
pub(crate) fn ship_served(dir: &Path) -> Result<(), String> {
    // The host of Windows has its own providers (`hd_host::served`).
    #[cfg(unix)]
    {
        // The image's key names them.
        install()?;
        crate::engine::served::ship(dir)?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// cost: one manifest lookup, and the stage's image made once per module.
fn load_tool(program: Program, unusable: fn(&str)) -> Result<Box<dyn Front>, String> {
    crate::engine::stage_runner(&[program], unusable)?.tool(program)
}

/// The sections that name a panic's frames.
const LINE_TABLE: [&str; 2] = ["hd.lines", "hd.positions"];
/// The sections that name functions.
pub(crate) const FUNCTION_NAMES: [&str; 3] = ["name", "hd.names", "hd.positions"];

/// What names the frames of a panic in `wasm`, whose line table is in it or,
/// in part, in the section `beside` it. cost: those sections, once.
pub(crate) fn line_table(wasm: &[u8], beside: &[u8]) -> Result<Vec<u8>, String> {
    let mut sections = hd_run::line_sections(wasm, &LINE_TABLE)?;
    let beside = [b"\0asm\x01\0\0\0", beside].concat();
    sections.extend(hd_run::line_sections(&beside, &LINE_TABLE)?);
    let mut table = hd_base::wire::Writer::default();
    crate::asked::build::put_sections(&mut table, &sections);
    Ok(table.bytes)
}

/// The text of `job` on the lexer stage. `hd` that cannot run the stage still
/// says what is wrong, on standard error and in `plain` words, and why they
/// are plain.
///
/// cost: the text, once each way; the first job loads the stage image.
fn told(kind: u8, bytes: &[u8], plain: impl FnOnce() -> String) -> String {
    let text = TEXTS
        .run_job(kind, bytes)
        .and_then(|text| String::from_utf8(text).map_err(|e| e.to_string()));
    text.unwrap_or_else(|why| {
        eprintln!("{}error: {why}", plain());
        String::new()
    })
}

/// The JSON line of an error that no stage found, which says `message`, or its
/// text line, with its end (`selfhost/src/diag/render.hd`).
///
/// cost: the text, once each way.
pub(crate) fn error_line(message: &str, json: bool) -> String {
    let mut job = hd_base::wire::Writer::default();
    job.u8(json.into());
    job.bytes
        .extend(hd_driver::command::error_report("", message));
    told(b'l', &job.bytes, || format!("{message}\n"))
}

/// The JSON summary line for a command's end (`cli.json.summary.common-fields`,
/// `selfhost/src/diag/render.hd`).
pub(crate) fn summary_line(
    errors: usize,
    warnings: usize,
    tests: [usize; 3],
    status: u8,
) -> String {
    let mut job = hd_base::wire::Writer::default();
    job.u64(errors as u64);
    job.u64(warnings as u64);
    for n in tests {
        job.u64(n as u64);
    }
    job.u8(status);
    told(b'u', &job.bytes, String::new)
}

/// The lines of a program's panic, from the positions in its module; none for
/// a module without them.
pub(crate) fn frame_lines(wasm: &[u8], trap: &[hd_run::RawFrame]) -> String {
    let Ok(table) = line_table(wasm, &[]) else {
        return String::new();
    };
    if trap.is_empty() {
        return String::new();
    }
    let mut job = hd_base::wire::Writer { bytes: table };
    job.len_of(trap);
    for (function, offset) in trap {
        job.u32(*function);
        job.u32(*offset);
    }
    told(b'f', &job.bytes, String::new)
}

/// Names each function of `wasm` in its `name` section
/// (`selfhost/src/diag/function_names.hd`), one of `names` by that, and
/// another by the module's sections `naming`.
///
/// cost: the names, and those sections, once each way.
pub(crate) fn name_functions(
    wasm: &mut Vec<u8>,
    naming: &[&str],
    names: &[(u32, &str)],
) -> Result<(), String> {
    // Its imports and its functions' types.
    let sections = hd_run::sections_of(wasm, &[2, 3], naming)?;
    let mut job = hd_base::wire::Writer::default();
    crate::asked::build::put_sections(&mut job, &sections);
    job.len_of(names);
    for (index, name) in names {
        job.u32(*index);
        job.str(name);
    }
    let section = TEXTS.run_job(b'n', &job.bytes)?;
    hd_run::cut_section(wasm, "name");
    wasm.extend(section);
    Ok(())
}

/// An engine's `profile` of `wasm`, or of the native image with that metadata,
/// with the names of its functions.
///
/// cost: the sections that name functions and the profile, once each way.
#[cfg(feature = "native")]
pub(crate) fn name_profile(wasm: &[u8], profile: &[u8]) -> Result<Vec<u8>, String> {
    let mut job = hd_base::wire::Writer::default();
    crate::asked::build::put_sections(&mut job, &hd_run::sections_of(wasm, &[2], &FUNCTION_NAMES)?);
    job.blob(profile);
    TEXTS.run_job(b's', &job.bytes)
}

/// Starts the host bindings' generators (`selfhost/src/host_abi`).
#[cfg(not(feature = "native"))]
pub(crate) fn start_host_abi() -> Result<HostAbi, String> {
    load_tool(Program::HostAbi, exit_unusable).map(HostAbi::new)
}

/// Starts the engine of durable runs (`selfhost/src/durable`).
pub(crate) fn start_durable() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Durable, exit_unusable)
}

/// Starts the stage that keeps the compile cache (`hd_cache::packed`).
pub(crate) fn start_cache() -> Result<hd_cache::packed::Running, String> {
    load_tool(Program::Cache, |_| ()).map(hd_stages::answering)
}

/// The driver/text stage for jobs outside a build. Reuses `DRIVER_RUNNER` when
/// installed so `driver.native` is loaded once per process.
static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| {
    if let Some(runner) = DRIVER_RUNNER.get() {
        return runner.tool(Program::Driver);
    }
    load_tool(Program::Driver, exit_unusable)
});

/// The image of `program` in this `hd`, which its first use makes.
///
/// cost: one manifest lookup (`O(log N)`).
pub(crate) fn stage_image(program: Program) -> Result<Image, String> {
    Ok(image_by(
        program,
        stage_hash(program)?,
        crate::engine::stage_image_key()?,
        crate::engine::stage_image,
    ))
}

/// The image that `make` makes of `program`, of manifest digest `hash`, on the
/// engine of key `engine`.
fn image_by(program: Program, hash: Hash128, engine: Hash128, make: Make) -> Image {
    let (key, file) = if crate::engine::STAGES_ON_NODE {
        (hash, program.wasm_file(hash))
    } else {
        program.image_key(engine, hash)
    };
    Image {
        hash,
        key,
        path: images_dir().join(file),
        program,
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
/// cost: one manifest lookup; the native compile once per module and cache, or
/// none in a release. Under [`keep_apart`], a copy of the cache's image, since
/// Windows removes no file that runs, or the compile when there is none.
#[cfg(feature = "native")]
pub(crate) fn program_image() -> Result<PathBuf, String> {
    let own = image_by(
        Program::Hd,
        stage_hash(Program::Hd)?,
        crate::engine::program_key()?,
        crate::engine::program_image,
    );
    let path = own.file()?;
    let Some(dir) = (apart() && path.starts_with(images_dir()))
        .then(uncached_images)
        .flatten()
    else {
        return Ok(path);
    };
    let copy = dir.join(path.file_name().unwrap_or_default());
    std::fs::copy(&path, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    Ok(copy)
}

/// The JavaScript glue of the program `hd`'s host traits, which the images'
/// folder keeps: a program writes it.
#[cfg(not(feature = "native"))]
pub(crate) fn program_glue() -> Result<String, String> {
    let dir = stages()?;
    let mut key = hd_base::StableHasher::new("selfhost-glue-v1");
    key.hash(dir.hash(Program::Hd)?);
    key.hash(dir.hash(Program::HostAbi)?);
    let name = format!("{}-{:032x}.mjs", Program::Hd.name(), key.finish().0);
    let path = images_dir().join(&name);
    if let Ok(glue) = std::fs::read_to_string(&path) {
        mark_used(&path);
        return Ok(glue);
    }
    let wasm = dir.read(Program::Hd)?;
    let said = hd_host_abi::schema::module_metadata(&wasm)?;
    let contract = said.contract.unwrap_or_default().encode();
    let tables = hd_host_abi::c::encode(&said.c_tables);
    let glue = start_host_abi()?.javascript(&contract, &tables)?;
    let dir = keep(|dir| crate::publish(&dir.join(&name), glue.as_bytes()))?;
    remove_unused(&dir);
    Ok(glue)
}

/// The file of the image of key `key`: `path`, or a file of this process alone
/// when that cannot be written. `make` makes it now when there is none, and
/// then the old ones of its folder go ([`remove_unused`]).
fn published(
    key: Hash128,
    path: &Path,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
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
    let image = make()?;
    let name = path.file_name().unwrap_or_default();
    let dir = keep(|dir| crate::publish(&dir.join(name), &image))?;
    remove_unused(&dir);
    Ok(dir.join(name))
}

/// The image `name` of the engine's own stage: the release's, or the cache's. Its
/// name says what made it.
///
/// cost: one look for each.
#[cfg(feature = "native")]
pub(crate) fn found(name: &str) -> Option<PathBuf> {
    if let Some(shipped) = stages().ok().map(|dir| dir.root().join(name))
        && shipped.is_file()
    {
        return Some(shipped);
    }
    let kept = images_dir().join(name);
    mark_used(&kept);
    kept.is_file().then_some(kept)
}

/// Keeps the image `name` of the engine's own stage. A cache that takes none
/// changes nothing but the time of the next command, and `keep` warns of it.
#[cfg(feature = "native")]
pub(crate) fn keep_image(name: &str, image: &[u8]) {
    if let Ok(dir) = keep(|dir| crate::publish(&dir.join(name), image)) {
        remove_unused(&dir);
    }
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
/// that is in use on Windows stays. An `hd` before the ending `native` named its
/// images `cwasm`.
///
/// cost: one look at each file of the folder, when an image is made.
fn remove_unused(dir: &Path) {
    for path in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e, "native" | "cwasm" | "wasm" | "lock" | "mjs"))
            && unused_for(&path).is_some_and(|time| time > KEPT)
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The image of key `key` that `path` in the cache holds, or this process's
/// own folder.
fn kept_image(key: Hash128, path: &Path) -> Option<PathBuf> {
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
    let put = |dir: &Path| {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write(dir)
    };
    let mut why = "no directory for this process alone".to_owned();
    if !apart() {
        let shared = images_dir();
        match put(&shared) {
            Ok(()) => return Ok(shared),
            Err(err) => why = err,
        }
        crate::warn_cache_write(&crate::cache_root(), &why);
    }
    let own = uncached_images().ok_or(why)?;
    put(own)?;
    Ok(own.to_owned())
}

/// This process's own directory for images, below the system's temporary
/// one, which no other user may write, since an image is code; `None` when
/// that cannot be made either.
static UNCACHED: OnceLock<Option<PathBuf>> = OnceLock::new();

fn uncached_images() -> Option<&'static Path> {
    UNCACHED
        .get_or_init(|| {
            let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
            let dir =
                std::env::temp_dir().join(format!("hd-stages-{}-{since}", std::process::id()));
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
    use super::*;
    use hd_base::SliceSort as _;

    /// A release's image is run where it is, if it is of the key that this
    /// `hd` and this machine need, and is not marked.
    #[cfg(feature = "native")]
    #[test]
    fn a_release_holds_images() -> Result<(), String> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-shipped-images");
        let key = |text: &str| hd_base::hash128(text.as_bytes());
        let wasm = b"\0asm\x01\0\0\0";
        let image = hd_run::artifact::encode(vec![1], wasm, key("ours"))?;
        let in_cache = Path::new("/cache/native/stages/hd-1.native");
        assert_eq!(shipped(&dir, key("ours"), in_cache), None);
        std::fs::write(dir.join("hd-1.native"), image).map_err(|e| e.to_string())?;
        assert_eq!(
            shipped(&dir, key("ours"), in_cache),
            Some(dir.join("hd-1.native"))
        );
        assert_eq!(shipped(&dir, key("other"), in_cache), None);
        Ok(())
    }

    /// Every program that a command may run is in a release, as an image or in
    /// `hd` as its own machine code. None is that only tests or the website's
    /// compiler run.
    #[cfg(feature = "native")]
    #[test]
    fn a_release_holds_every_programs_image() {
        let dir = StageDir::dev().expect("checkout stages");
        for (file, _) in dir.files() {
            let name = file.strip_suffix(".wasm").unwrap_or(file);
            let run = Program::RUN.iter().any(|p| p.name() == name);
            let others = [
                "abi_model",
                "cases",
                "conformance",
                "edit",
                "page",
                "syntax",
                "tir_view",
            ];
            assert!(run != others.contains(&name), "{name}");
        }
    }

    /// On Node, `published` copies the verified `.wasm` to an immutable
    /// hash-named file in the images folder; replacing the source stage file
    /// afterwards never makes Node run the replacement.
    #[cfg(not(feature = "native"))]
    #[test]
    fn a_replaced_node_stage_file_does_not_run() -> Result<(), String> {
        use hd_driver::selfhost::StageRunner as _;
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-node-stage-copy");
        let stages = dir.join("stages");
        StageDir::dev()?.copy_to(&stages, &[Program::Driver], "")?;
        let opened = StageDir::open(&stages, None, "test")?;
        let hash = opened.hash(Program::Driver)?;
        let path = images_dir().join(Program::Driver.wasm_file(hash));
        let copied = published(hash, &path, || {
            crate::engine::stage_image(&opened.read(Program::Driver)?, hash)
        })?;
        assert_ne!(copied, stages.join("driver.wasm"));
        // Replace the original stage file after verification and before Node opens it.
        std::fs::write(stages.join("driver.wasm"), b"corrupted").map_err(|e| e.to_string())?;
        let host = keep(hd_stages::node::keep_host)?;
        let runner = hd_stages::node::NodeStages::new(
            &[(Program::Driver, copied.as_path())],
            &host,
            crate::node::node_program(),
            |_| (),
        );
        let mut job = vec![0u8; 16];
        job.push(b'r');
        let [answer, ..] = runner
            .tool(Program::Driver)?
            .run(job, &mut |_| Vec::new())?;
        assert!(answer.is_some());
        Ok(())
    }

    /// An image goes five days after its last use, and a use marks it at most
    /// once an hour; other files stay.
    #[test]
    fn an_image_that_nothing_uses_goes() -> std::io::Result<()> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-unused-images");
        let hours_ago = |hours| std::time::SystemTime::now() - Duration::from_hours(hours);
        for (name, hours) in [
            ("old.native", 121),
            ("old.cwasm", 121),
            ("old.wasm", 121),
            ("old.lock", 121),
            ("old.mjs", 121),
            ("used.native", 121),
            ("kept.native", 119),
            ("host.js", 121),
        ] {
            std::fs::File::create(dir.join(name))?.set_modified(hours_ago(hours))?;
        }
        mark_used(&dir.join("used.native"));
        remove_unused(&dir);
        // cost: the test's own eight files.
        let mut left: Vec<_> = std::fs::read_dir(&dir)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<Result<_, _>>()?;
        left.sort_stable();
        assert_eq!(left, ["host.js", "kept.native", "used.native"]);
        let recent = hours_ago(0) - Duration::from_mins(59);
        std::fs::File::options()
            .append(true)
            .open(dir.join("used.native"))?
            .set_modified(recent)?;
        mark_used(&dir.join("used.native"));
        assert_eq!(dir.join("used.native").metadata()?.modified()?, recent);
        Ok(())
    }
}

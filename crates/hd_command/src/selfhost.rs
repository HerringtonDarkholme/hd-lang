//! The programs in hd that this `hd` runs (`hd_program`): the command with the
//! compiler in it, and what names the frames of a standalone executable's panic.
//!
//! Their modules are files (`lib/stages/` beside a shipped binary,
//! `$HD_HOME/stages/<hash>/` for `cargo install`, `HD_STAGES`, or a checkout's
//! `target/stages/`), and their images are made here and cached: a module, not an
//! image, so the `hd` that built them need not have this one's engine. A release
//! holds the images alone ([`ship`]), as rustc and Go ship a compiler that is ready
//! to run.
//!
//! An image is kept in `<cache>/native/stages/` under the key of its module and
//! of the engine. When the cache takes no
//! file, the command keeps its images in a folder of its own ([`keep`]): a
//! cache changes no command's result (`cli.cache.obj.derived`).
//! An image that no `hd` has used for five days goes when one is made
//! ([`remove_unused`]).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use hd_base::Hash128;
use hd_program::{FRAMES, HD, Programs};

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
pub(crate) fn programs() -> Result<&'static Programs, String> {
    static PROGRAMS: OnceLock<Result<Programs, String>> = OnceLock::new();
    PROGRAMS
        .get_or_init(|| {
            let found = crate::stdlib::resolve_installed(
                "HD_STAGES",
                "lib/stages",
                CARGO_INSTALLED.get().map(PathBuf::as_path),
                "install a complete hd release or set HD_STAGES",
                "reinstall with `cargo install --force hd-lang`, or set HD_STAGES",
            )?;
            let dev = hd_program::DEV_PROGRAMS.map(PathBuf::from);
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
            Programs::open(&root, expected, remedy)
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

/// A program's machine code.
pub(crate) struct Image {
    key: Hash128,
    path: PathBuf,
    program: &'static str,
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
    /// image.
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        let dir = programs()?;
        if let Some(shipped) = shipped(dir.root(), self.key, &self.path) {
            return Ok(shipped);
        }
        published(dir, self.program, self.make, self.key, &self.path)
    }
}

/// The image of key `key` that the release's folder `dir` holds under the
/// name that `path` has in the cache. One that this machine cannot run has
/// another key (`hd_host::stage_key`), so it is not found.
fn shipped(dir: &Path, key: Hash128, path: &Path) -> Option<PathBuf> {
    let file = dir.join(path.file_name()?);
    crate::engine::has_stage_image(&file, key).then_some(file)
}

/// `hd --stage-images DIR`: writes what a release has in `lib/stages/`: the images
/// of the programs, and a versioned `hd-stages.manifest`.
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let images = programs()?.write_images(dir, version, crate::default_jobs());
    images.map(|_| ())
}

/// The file of the image that a standalone executable holds to name the frames of
/// its panic, which its first use makes.
///
/// cost: one manifest lookup; the native compile once per module and cache.
pub(crate) fn frames_image() -> Result<PathBuf, String> {
    image_by(FRAMES, crate::engine::stage_image)?.file()
}

/// The image that `make` makes of `program`.
fn image_by(program: &'static str, make: Make) -> Result<Image, String> {
    let module = programs()?.hash(program)?;
    let (key, file) = hd_program::image_key(program, crate::engine::image_key()?, module);
    Ok(Image {
        key,
        path: images_dir().join(file),
        program,
        make,
    })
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
pub(crate) fn program_image() -> Result<PathBuf, String> {
    let own = image_by(HD, crate::engine::program_image)?;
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

/// The file of the image of `program`, of key `key`: `path`, or a file of this
/// process alone when that cannot be written. `make` makes it now when there
/// is none (reading and verifying `program`'s `.wasm` from `stages`), and then
/// the old ones of its folder go ([`remove_unused`]).
fn published(
    stages: &Programs,
    program: &'static str,
    make: Make,
    key: Hash128,
    path: &Path,
) -> Result<PathBuf, String> {
    if let Some(kept) = kept_image(key, path) {
        return Ok(kept);
    }
    let first = only_maker(path);
    if first.is_some() && crate::engine::has_stage_image(path, key) {
        return Ok(path.to_owned());
    }
    let image = make(&stages.read(program)?, key)?;
    let name = path.file_name().unwrap_or_default();
    let dir = keep(|dir| crate::publish(&dir.join(name), &image))?;
    remove_unused(&dir);
    Ok(dir.join(name))
}

/// Waits until nobody else makes the image at `path`, which the caller then looks
/// for again: runs and threads that need it together make it once, and the lock ends
/// with what holds it. `None` where the cache takes no file, or none of this process
/// ([`keep_apart`]): then each makes its own.
fn only_maker(path: &Path) -> Option<hd_host::LockFile> {
    path.parent()
        .filter(|_| !apart())
        .and_then(|dir| std::fs::create_dir_all(dir).ok())
        .and_then(|()| std::fs::File::create(path.with_extension("lock")).ok())
        .map(hd_host::LockFile::from)
        .filter(|file| file.lock().is_ok())
}

/// The file of the image `name`, whose name says what made it, which `make` makes now
/// when there is none ([`found`]). `None` where it cannot be kept.
#[cfg(unix)]
pub(crate) fn found_or_made(
    name: &str,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Option<PathBuf>, String> {
    if let Some(found) = found(name) {
        return Ok(Some(found));
    }
    let first = only_maker(&images_dir().join(name));
    if first.is_some()
        && let Some(made) = found(name)
    {
        return Ok(Some(made));
    }
    keep_image(name, &make()?);
    Ok(found(name))
}

/// The image `name` of the engine's own stage: the release's, or the cache's. Its
/// name says what made it.
///
/// cost: one look for each.
pub(crate) fn found(name: &str) -> Option<PathBuf> {
    if let Some(shipped) = programs().ok().map(|dir| dir.root().join(name))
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
/// store a compiled entry (`docs/compiler/cache.md` §5.4).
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
        let _ = std::fs::remove_dir_all(dir);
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

    /// Threads that need one image at once make it once: those that wait find it.
    #[test]
    fn one_thread_makes_an_image() {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-one-maker");
        let (path, made) = (dir.join("one.native"), std::sync::atomic::AtomicU32::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                // cost: eight threads, whatever the input.
                scope.spawn(|| {
                    let first = only_maker(&path);
                    assert!(first.is_some());
                    if !path.exists() {
                        made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(5));
                        std::fs::write(&path, "image").expect("an image");
                    }
                });
            }
        });
        assert_eq!(made.into_inner(), 1);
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

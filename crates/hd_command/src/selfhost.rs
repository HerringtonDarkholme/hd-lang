//! The compiler's stages written in hd (#3389), loaded from files beside the
//! binary (`lib/stages/`), `$HD_HOME/stages/<hash>/`, `HD_STAGES`, or a
//! checkout's `target/stages/` (`hd_stages::StageDir`). Built-in `hd_native`
//! machine code runs only when its compiled digest matches the manifest's.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use hd_base::Hash128;
use hd_driver::selfhost::{Front, Ported};
#[cfg(not(feature = "wasmtime"))]
use hd_stages::host_abi::HostAbi;
use hd_stages::{Program, StageDir};

use crate::node::exit_unusable;

static CARGO_INSTALLED: OnceLock<PathBuf> = OnceLock::new();

pub fn use_installed_images(dir: &str) {
    let _ = CARGO_INSTALLED.set(PathBuf::from(dir));
}

/// `HD_STAGES`, then `lib/stages` beside a shipped executable, then
/// `cargo install`'s folder, else the checkout's `target/stages`.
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

pub(crate) fn stage_hash(program: Program) -> Result<Hash128, String> {
    stages()?.hash(program)
}

pub(crate) fn install() -> Result<(), String> {
    hd_base::syntax::install_lexer(hd_base::syntax::Lexer {
        modules: |job, ask| TEXTS.modules(job, ask),
        reports: |job, ask| TEXTS.reports(job, ask),
        places: |job, ask| TEXTS.places(job, ask),
    });
    let dir = stages()?;
    let (key, keys) = (
        dir.hash(Program::Front)?,
        [
            (Ported::Opt, dir.hash(Program::Opt)?),
            (Ported::Code, dir.hash(Program::Code)?),
        ],
    );
    let runner = crate::engine::stage_runner(
        &[Program::Front, Program::Opt, Program::Code],
        exit_unusable,
    )?;
    hd_driver::selfhost::install(runner, key, &keys)
}

#[cfg(feature = "wasmtime")]
pub(crate) struct Image {
    pub(crate) hash: Hash128,
    key: Hash128,
    path: PathBuf,
    program: Program,
    make: Make,
}

#[cfg(feature = "wasmtime")]
type Make = fn(&[u8], Hash128) -> Result<Vec<u8>, String>;

#[cfg(feature = "wasmtime")]
impl Image {
    pub(crate) fn file(&self) -> Result<PathBuf, String> {
        let dir = stages()?;
        if let Some(shipped) = shipped(dir.root(), self.key, &self.path) {
            return Ok(shipped);
        }
        published(dir, self.program, self.make, self.key, &self.path)
    }
}

#[cfg(feature = "wasmtime")]
fn shipped(dir: &Path, key: Hash128, path: &Path) -> Option<PathBuf> {
    let file = dir.join(path.file_name()?);
    crate::engine::has_stage_image(&file, key).then_some(file)
}

#[cfg(feature = "wasmtime")]
pub(crate) fn ship(dir: &Path) -> Result<(), String> {
    stages()?.copy_to(dir, &Program::RUN, env!("CARGO_PKG_VERSION"))?;
    let dest = StageDir::open(
        dir,
        Some(env!("CARGO_PKG_VERSION")),
        "rerun `hd --stage-images`",
    )?;
    let images = Program::RUN
        .into_iter()
        .filter(|&p| !dest.hash(p).is_ok_and(|h| hd_stages_wasmtime::holds(p, h)));
    hd_stages_wasmtime::write_images(&dest, dir, images, crate::default_jobs()).map(|_| ())
}

fn load_tool(program: Program, unusable: fn(&str)) -> Result<Box<dyn Front>, String> {
    crate::engine::stage_runner(&[program], unusable)?.tool(program)
}

pub(crate) fn start_reporter() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Diag, |_| ())
}
#[cfg(not(feature = "wasmtime"))]
pub(crate) fn start_host_abi() -> Result<HostAbi, String> {
    load_tool(Program::HostAbi, exit_unusable).map(HostAbi::new)
}
pub(crate) fn start_durable() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Durable, exit_unusable)
}
pub(crate) fn start_cache() -> Result<Box<dyn Front>, String> {
    load_tool(Program::Cache, |_| ())
}
static TEXTS: hd_stages::Texts = hd_stages::Texts::new(|| load_tool(Program::Lex, exit_unusable));

#[cfg(feature = "wasmtime")]
pub(crate) fn stage_image(program: Program) -> Result<Image, String> {
    Ok(image_by(
        program,
        stage_hash(program)?,
        crate::engine::stage_image_key()?,
        crate::engine::stage_image,
    ))
}

#[cfg(feature = "wasmtime")]
fn image_by(program: Program, hash: Hash128, engine: Hash128, make: Make) -> Image {
    let (key, file) = program.image_key(engine, hash);
    Image {
        hash,
        key,
        path: images_dir().join(file),
        program,
        make,
    }
}

static APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn keep_apart() {
    APART.store(true, std::sync::atomic::Ordering::Relaxed);
}
fn apart() -> bool {
    APART.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(feature = "wasmtime")]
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

#[cfg(not(feature = "wasmtime"))]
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
    let glue = crate::host_text::javascript(&dir.read(Program::Hd)?)?;
    let dir = keep(|dir| crate::publish(&dir.join(&name), glue.as_bytes()))?;
    remove_unused(&dir);
    Ok(glue)
}

#[cfg(feature = "wasmtime")]
fn published(
    stages: &StageDir,
    program: Program,
    make: Make,
    key: Hash128,
    path: &Path,
) -> Result<PathBuf, String> {
    if let Some(kept) = kept_image(key, path) {
        return Ok(kept);
    }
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
    let image = make(&stages.read(program)?, key)?;
    let name = path.file_name().unwrap_or_default();
    let dir = keep(|dir| crate::publish(&dir.join(name), &image))?;
    remove_unused(&dir);
    Ok(dir.join(name))
}

const KEPT: Duration = Duration::from_hours(5 * 24);
const MARKED: Duration = Duration::from_hours(1);

fn unused_for(path: &Path) -> Option<Duration> {
    path.metadata().ok()?.modified().ok()?.elapsed().ok()
}

fn mark_used(path: &Path) {
    if unused_for(path).is_some_and(|time| time > MARKED)
        && let Ok(file) = std::fs::File::options().append(true).open(path)
    {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

fn remove_unused(dir: &Path) {
    for path in std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        if path
            .extension()
            .is_some_and(|e| e == "cwasm" || e == "lock" || e == "mjs")
            && unused_for(&path).is_some_and(|time| time > KEPT)
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(feature = "wasmtime")]
fn kept_image(key: Hash128, path: &Path) -> Option<PathBuf> {
    let own = UNCACHED.get().and_then(Option::as_ref);
    let kept = std::iter::once(path.to_owned())
        .chain(own.map(|dir| dir.join(path.file_name().unwrap_or_default())))
        .find(|path| crate::engine::has_stage_image(path, key))?;
    mark_used(&kept);
    Some(kept)
}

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
            make.create(&dir).ok().map(|()| dir)
        })
        .as_deref()
}

pub(crate) fn finish() {
    if let Some(Some(dir)) = UNCACHED.get() {
        let _ = hd_project::deps::cache::remove_tree(dir);
    }
}

fn images_dir() -> PathBuf {
    crate::cache_root().join("native").join("stages")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hd_base::SliceSort as _;

    #[cfg(feature = "wasmtime")]
    #[test]
    fn a_release_holds_images() -> Result<(), String> {
        let root = std::env::temp_dir();
        let dir = hd_testkit::Scratch::new(&root.to_string_lossy(), "hd-shipped-images");
        let key = |text: &str| hd_base::hash128(text.as_bytes());
        let image = hd_run::artifact::encode(vec![1], b"\0asm\x01\0\0\0", key("ours"))?;
        let in_cache = Path::new("/cache/native/stages/hd-1.cwasm");
        assert_eq!(shipped(&dir, key("ours"), in_cache), None);
        std::fs::write(dir.join("hd-1.cwasm"), image).map_err(|e| e.to_string())?;
        assert_eq!(
            shipped(&dir, key("ours"), in_cache),
            Some(dir.join("hd-1.cwasm"))
        );
        assert_eq!(shipped(&dir, key("other"), in_cache), None);
        Ok(())
    }

    #[cfg(feature = "wasmtime")]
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
                "packages",
                "page",
                "syntax",
                "tir_view",
            ];
            assert!(run != others.contains(&name), "{name}");
        }
    }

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
            std::fs::File::create(dir.join(name))?.set_modified(hours_ago(hours))?;
        }
        mark_used(&dir.join("used.cwasm"));
        remove_unused(&dir);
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

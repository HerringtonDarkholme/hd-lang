//! The native-image boundary authorized by #2385: hd loads an artifact
//! the user selected, an artifact its build/install command produced, or
//! the image of a module hd built itself that it keeps in its compiled
//! cache (`code_cache::compile_image`).

#[cfg(feature = "compiler")]
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "compiler")]
use hd_base::Hash128;
use hd_run::LoadError;
use hd_run::artifact::{Native, Source};

use crate::{EngineConfig, Module, NativeEngine, RuntimeProfile};

/// The engine of release images: a plain run's has no epoch checks, one with
/// a time limit or sampling needs them. The choice is in the image's key
/// ([`precompile_key`]): an image of one choice never loads into the other's
/// engine.
fn engine(jobs: usize, epochs: bool) -> Result<NativeEngine, String> {
    engine_of(EngineConfig {
        compilation_jobs: jobs,
        epochs,
        ..EngineConfig::default()
    })
}

/// The engine of the compiler's own stages: a plain run's, without the
/// program's profiler (`EngineConfig::profiler`).
pub(crate) fn stage_engine(jobs: usize, metered: bool) -> Result<NativeEngine, String> {
    engine_of(EngineConfig {
        compilation_jobs: jobs,
        epochs: false,
        profiler: None,
        metered,
        ..EngineConfig::default()
    })
}

fn engine_of(config: EngineConfig) -> Result<NativeEngine, String> {
    let shared = crate::cache::ondemand(&config)?;
    Ok(NativeEngine {
        config,
        engine: Arc::clone(&shared.engine),
        profile: RuntimeProfile::Default,
    })
}

/// What an image names as the engine that runs it, without or with epoch checks.
#[cfg(feature = "compiler")]
pub fn compatibility(epochs: bool) -> Result<u64, String> {
    engine(1, epochs).map(|engine| engine.engine.compatibility())
}

/// The native compiler's version, target and compilation settings, with
/// or without epoch checks.
#[cfg(feature = "compiler")]
pub fn precompile_key(epochs: bool) -> Result<Hash128, String> {
    engine(1, epochs).map(|engine| crate::code_cache::salt(&engine.engine))
}

/// [`precompile_key`] of a compiler stage's image ([`precompile_stage`]).
#[cfg(feature = "compiler")]
pub fn stage_key(metered: bool) -> Result<Hash128, String> {
    stage_engine(1, metered).map(|engine| crate::code_cache::salt(&engine.engine))
}

/// Compiles a release image, without the code cache.
#[cfg(feature = "compiler")]
pub fn precompile(wasm: &[u8], jobs: usize, epochs: bool) -> Result<Vec<u8>, String> {
    precompile_on(&engine(jobs, epochs)?, wasm)
}

/// Compiles the image of a compiler stage, which [`crate::Stage::load`]
/// loads. Its code counts the instructions it runs when `metered`
/// (`EngineConfig::metered`).
#[cfg(feature = "compiler")]
pub fn precompile_stage(wasm: &[u8], jobs: usize, metered: bool) -> Result<Vec<u8>, String> {
    precompile_on(&stage_engine(jobs, metered)?, wasm)
}

/// The image of stage `name` that folder `dir` keeps, of `wasm`, for the
/// tests: every test process that has the same module maps one file. When it
/// is missing the first process makes it, on every core, and the others wait.
/// It takes the machine code of each function that did not change since the
/// last image of `name` there, as [`precompile_reusing`] does, and replaces
/// that image.
///
/// cost: one engine and one look at the file; a compile of a new module, and
/// after an edit of one function the translation of each function and the hash
/// of it.
#[cfg(feature = "compiler")]
pub fn kept_stage(dir: &Path, name: &str, wasm: &[u8]) -> Result<PathBuf, String> {
    let jobs = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let engine = stage_engine(jobs, false)?;
    let salt = crate::code_cache::salt(&engine.engine);
    let mut key = hd_base::StableHasher::new("kept-stage-v1");
    key.hash(salt);
    key.hash(hd_base::hash128(wasm));
    let key = key.finish();
    let file = format!("{name}-{:032x}.native", key.0);
    let path = dir.join(&file);
    let kept = || Native::open(&path).is_ok_and(|image| image.key == key);
    if kept() {
        return Ok(path);
    }
    let io = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(io)?;
    let lock = std::fs::File::create(dir.join(format!("{name}.lock"))).map_err(io)?;
    let lock = hd_cache::LockFile::from(lock);
    lock.lock().map_err(io)?;
    if kept() {
        return Ok(path);
    }
    let packs = crate::code_cache::owned(hd_cache::LooseStore::new(dir.join("functions")));
    let image = if let Some(packs) = packs {
        crate::code_cache::precompile_with(&*packs, &engine.engine, name.as_bytes(), wasm)
            .0
            .map_err(|e| format!("{e:#}"))?
    } else {
        precompile_on(&engine, wasm)?
    };
    let image = hd_run::artifact::encode(image, wasm, key)?;
    // Under its name only when it is whole.
    let mut new = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
    std::io::Write::write_all(&mut new, &image).map_err(io)?;
    new.persist(&path).map_err(|e| io(e.error))?;
    // cost: the folder's few files, once per image made. One that a process
    // still maps stays its own.
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?.file_name();
        let old = entry.to_string_lossy();
        let of_name = old.strip_prefix(name).is_some_and(|k| k.starts_with('-'));
        if of_name && old.ends_with(".native") && old != *file {
            let _ = std::fs::remove_file(dir.join(&*old));
        }
    }
    Ok(path)
}

/// Compiles the image of hd's own program, which an ordinary run loads. hd's
/// own link wrote the module `wasm` (`EngineConfig::linked`), so it may be one
/// for the system's memory, whose functions are not in Wasm. Its code counts the
/// instructions it runs when `metered` (`EngineConfig::metered`).
#[cfg(feature = "compiler")]
pub fn precompile_program(wasm: &[u8], jobs: usize, metered: bool) -> Result<Vec<u8>, String> {
    let config = EngineConfig {
        compilation_jobs: jobs,
        epochs: false,
        profiler: None,
        linked: true,
        metered,
        ..EngineConfig::default()
    };
    precompile_on(&engine_of(config)?, wasm)
}

#[cfg(feature = "compiler")]
fn precompile_on(engine: &NativeEngine, wasm: &[u8]) -> Result<Vec<u8>, String> {
    let _trace = precompile_span(engine.config.compilation_jobs);
    let image = engine.engine.precompile_module(wasm);
    image.map_err(|e| format!("{e:#}"))
}

#[cfg(feature = "compiler")]
fn precompile_span(jobs: usize) -> hd_base::trace::Span {
    hd_base::trace::span("phase", || format!("native precompile jobs={jobs}"))
}

/// [`precompile`] that reuses the machine code of each function that the last
/// build of `artifact` (its output path) had too, from the installed code
/// cache (#2826); without one, [`precompile`]. The image is the same either
/// way. `linked` says that hd's own link wrote the module for this engine
/// (`EngineConfig::linked`).
#[cfg(feature = "compiler")]
pub fn precompile_reusing(
    wasm: &[u8],
    jobs: usize,
    artifact: &[u8],
    epochs: bool,
    linked: bool,
) -> Result<Vec<u8>, String> {
    let engine = engine_of(EngineConfig {
        compilation_jobs: jobs,
        epochs,
        linked,
        ..EngineConfig::default()
    })?;
    let Some(packs) = crate::code_cache::installed() else {
        return precompile_on(&engine, wasm);
    };
    let span = precompile_span(jobs);
    let (image, stats) =
        crate::code_cache::precompile_with(&*packs, &engine.engine, artifact, wasm);
    drop(span);
    drop(hd_base::trace::span("phase", || {
        format!(
            "native precompile: compiled {}, reused {}",
            stats.compiled, stats.hits
        )
    }));
    image.map_err(|e| format!("{e:#}"))
}

/// Loads the same native image for an embedder's ordinary host registration.
///
/// # Safety
/// The image must be produced by a compatible native compiler and remain
/// unchanged while its code is mapped.
pub unsafe fn load(native: &Native) -> Result<(NativeEngine, Module), String> {
    // An image is a plain run's, or has epoch checks; the engine refuses it
    // in the other's, so the second engine is made only for an
    // image with them.
    // SAFETY: the caller's contract.
    unsafe { load_on(native, &[|| engine(1, false), || engine(1, true)]) }
}

/// Loads the image of a compiler stage ([`precompile_stage`]).
///
/// # Safety
/// As [`load`].
pub(crate) unsafe fn load_stage(native: &Native) -> Result<(NativeEngine, Module), String> {
    // SAFETY: the caller's contract.
    unsafe {
        load_on(
            native,
            &[|| stage_engine(1, false), || stage_engine(1, true)],
        )
    }
}

/// The code of `native` on `engine`, which refuses another engine's.
///
/// # Safety
/// As [`load`].
pub(crate) unsafe fn map(
    engine: &hd_engine::Engine,
    native: &Native,
) -> hd_engine::Result<hd_engine::Module> {
    match native.source() {
        // SAFETY: the caller chose this native-code artifact, or hd produced
        // it. The open handle is the same file that supplied its metadata;
        // build/install publish new files instead of rewriting mapped images.
        Source::File(file) => unsafe {
            hd_engine::Module::deserialize_open_file_at(
                engine,
                file.try_clone()?,
                native.offset(),
                usize::try_from(native.len())?,
            )
        },
        // SAFETY: as above, and the engine copies the bytes.
        Source::Memory(bytes) => unsafe { hd_engine::Module::deserialize(engine, bytes) },
    }
}

/// Loads `native` on the first of `engines` that takes it.
///
/// # Safety
/// As [`load`].
unsafe fn load_on(
    native: &Native,
    engines: &[fn() -> Result<NativeEngine, String>],
) -> Result<(NativeEngine, Module), String> {
    crate::host::start_clock();
    let _trace = hd_base::trace::span("phase", || "native map image".into());
    let mut first = None;
    let mut loaded = None;
    for engine in engines {
        let engine = engine()?;
        // SAFETY: the caller's contract.
        match unsafe { map(&engine.engine, native) } {
            Ok(module) => {
                loaded = Some((engine, module));
                break;
            }
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    let Some((engine, module)) = loaded else {
        let e = first.map_or_else(String::new, |e| format!("{e:#}"));
        return Err(format!(
            "incompatible native module: {e}; rebuild with `hd build --release`, or build `--format wasm` for a portable module"
        ));
    };
    let package = engine
        .package_for_summary(&native.metadata, native.summary, &module)
        .map_err(|e| match e {
            LoadError::NotHd(message) | LoadError::Engine(message) => message,
        })?;
    let report = native
        .summary
        .has_cycles
        .then(|| crate::checked_report::Report::read(&native.metadata))
        .flatten();
    let module = Module(Arc::new(module), report, package);
    Ok((engine, module))
}

/// The module `image` holds, or `None` when this engine cannot run it
/// (another version, target or setting), which is a miss.
#[cfg(feature = "compiler")]
#[must_use]
pub fn load_image(engine: &hd_engine::Engine, image: &[u8]) -> Option<hd_engine::Module> {
    let _trace = hd_base::trace::span("phase", || "native load image".into());
    // SAFETY: `image` is `Module::serialize` output that hd wrote to a
    // private entry of its compiled cache: owner-only, read only when the
    // reader owns it alone, with its key in the header and a checksum over
    // its bytes (`code_cache::Packs`), the rules its function packs of
    // native code already follow. The engine checks that the image is of its
    // own version and settings before it maps any code.
    unsafe { hd_engine::Module::deserialize(engine, image) }.ok()
}

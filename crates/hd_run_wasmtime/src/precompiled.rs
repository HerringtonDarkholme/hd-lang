//! The native-image boundary authorized by #2385: hd loads an artifact
//! the user selected, an artifact its build/install command produced, or
//! the image of a module hd built itself that it keeps in its compiled
//! cache (`code_cache::compile_image`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hd_base::Hash128;
use hd_run::{LoadError, artifact::Native};

use crate::{EngineConfig, Module, RuntimeProfile, WasmtimeEngine};

pub(crate) fn engine(jobs: usize, epochs: bool) -> Result<WasmtimeEngine, String> {
    engine_with(jobs, false, epochs)
}

/// The engine of the compiler's own stages: a plain run's, without the
/// program's profiler (`EngineConfig::profiler`), for the processors of
/// [`FEATURES`].
pub(crate) fn stage_engine(jobs: usize, metered: bool) -> Result<WasmtimeEngine, String> {
    stage_engine_with(jobs, metered, false)
}

fn stage_engine_with(jobs: usize, metered: bool, reuse: bool) -> Result<WasmtimeEngine, String> {
    let config = stage_config(jobs, metered);
    let mut options = crate::engine::wasmtime_config(config);
    portable(&mut options).map_err(|e| format!("{e:#}"))?;
    // Nothing asks where in its module a stage's machine code is from, and the
    // map is a fifth of a release's image. An engine that has maps loads it.
    options.generate_address_map(false);
    engine_from(config, options, reuse)
}

/// The processor features that a stage's image uses, by the names of
/// Cranelift and of the standard library: those of a level that nearly every
/// machine of the target has, and no other that this one has. So a release
/// makes the images on its own machine, their keys are the same on a user's,
/// and that machine compiles none (`hd_command`'s `selfhost.rs`). Go
/// (`GOAMD64`) and the Linux distributions pick a level the same way.
///
/// x86-64-v3, which processors have since 2013 (Intel) and 2015 (AMD).
#[cfg(target_arch = "x86_64")]
const FEATURES: &[(&str, &str)] = &[
    ("has_cmpxchg16b", "cmpxchg16b"),
    ("has_sse3", "sse3"),
    ("has_ssse3", "ssse3"),
    ("has_sse41", "sse4.1"),
    ("has_sse42", "sse4.2"),
    ("has_popcnt", "popcnt"),
    ("has_avx", "avx"),
    ("has_avx2", "avx2"),
    ("has_fma", "fma"),
    ("has_bmi1", "bmi1"),
    ("has_bmi2", "bmi2"),
    ("has_lzcnt", "lzcnt"),
];
/// Every Mac with an Apple processor has the atomic instructions.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
const FEATURES: &[(&str, &str)] = &[("has_lse", "lse")];
#[cfg(not(any(
    target_arch = "x86_64",
    all(target_arch = "aarch64", target_os = "macos")
)))]
const FEATURES: &[(&str, &str)] = &[];

/// Has `options` compile for [`FEATURES`], or on a machine without one of
/// them for that machine alone, as every other engine does: its images have
/// other keys.
fn portable(options: &mut wasmtime::Config) -> wasmtime::Result<()> {
    if !FEATURES.iter().all(|(_, name)| here(name)) {
        return Ok(());
    }
    // A named target takes nothing from the machine.
    options.target(env!("HD_TARGET_TRIPLE"))?;
    for (flag, _) in FEATURES {
        // SAFETY: the flag lets Cranelift use instructions that this machine
        // has, and wasmtime asks that of any machine that loads the image.
        #[allow(unsafe_code)]
        unsafe {
            options.cranelift_flag_enable(flag);
        }
    }
    Ok(())
}

/// Whether this machine has the processor feature `name` of [`FEATURES`].
#[cfg(target_arch = "x86_64")]
fn here(name: &str) -> bool {
    match name {
        "cmpxchg16b" => std::is_x86_feature_detected!("cmpxchg16b"),
        "sse3" => std::is_x86_feature_detected!("sse3"),
        "ssse3" => std::is_x86_feature_detected!("ssse3"),
        "sse4.1" => std::is_x86_feature_detected!("sse4.1"),
        "sse4.2" => std::is_x86_feature_detected!("sse4.2"),
        "popcnt" => std::is_x86_feature_detected!("popcnt"),
        "avx" => std::is_x86_feature_detected!("avx"),
        "avx2" => std::is_x86_feature_detected!("avx2"),
        "fma" => std::is_x86_feature_detected!("fma"),
        "bmi1" => std::is_x86_feature_detected!("bmi1"),
        "bmi2" => std::is_x86_feature_detected!("bmi2"),
        "lzcnt" => std::is_x86_feature_detected!("lzcnt"),
        _ => false,
    }
}
/// The others are in every machine of the target.
#[cfg(not(target_arch = "x86_64"))]
fn here(_: &str) -> bool {
    true
}

fn stage_config(jobs: usize, metered: bool) -> EngineConfig {
    EngineConfig {
        profiler: None,
        metered,
        ..release(jobs, false)
    }
}

fn release(jobs: usize, epochs: bool) -> EngineConfig {
    EngineConfig {
        compilation_jobs: jobs,
        epochs,
        ..EngineConfig::pipeline(hd_base::OptLevel::Optimized)
    }
}

/// The release engine; `reuse` turns Cranelift's function cache on, which
/// leaves its compatibility hash, and so the image, unchanged.
///
/// An image has epoch checks when `epochs` (`EngineConfig::epochs`): a
/// plain run's has none, a run with a time limit or sampling needs them.
/// The choice is in wasmtime's compatibility hash, and so in the image's
/// key ([`precompile_key`]): an image of one choice never loads into the
/// other's engine.
///
/// Without Wasmtime's inliner (#2839), which holds every function's CLIF
/// and compiler context until the module is linked: 3.6 GB for a 6 MB
/// module. Wasmtime then compiles each function as it translates it, so a
/// precompile holds the module's output and one function per thread.
pub(crate) fn engine_with(
    jobs: usize,
    reuse: bool,
    epochs: bool,
) -> Result<WasmtimeEngine, String> {
    engine_of(release(jobs, epochs), reuse)
}

fn engine_of(config: EngineConfig, reuse: bool) -> Result<WasmtimeEngine, String> {
    engine_from(config, crate::engine::wasmtime_config(config), reuse)
}

fn engine_from(
    config: EngineConfig,
    mut options: wasmtime::Config,
    reuse: bool,
) -> Result<WasmtimeEngine, String> {
    options.compiler_inlining(wasmtime::Inlining::No);
    if reuse {
        crate::code_cache::configure_with(&mut options).map_err(|e| format!("{e:#}"))?;
    }
    let engine = wasmtime::Engine::new(&options).map_err(|e| format!("{e:#}"))?;
    Ok(WasmtimeEngine {
        config,
        engine: Arc::new(engine),
        profile: RuntimeProfile::Default,
    })
}

/// The native compiler's version, target and compilation settings, with
/// or without epoch checks.
pub fn precompile_key(epochs: bool) -> Result<Hash128, String> {
    engine(1, epochs).map(|engine| crate::code_cache::salt(&engine.engine))
}

/// Whose machine code this engine's images hold.
pub const MAKER: hd_run::artifact::Maker = if cfg!(own_engine) {
    hd_run::artifact::Maker::Hd
} else {
    hd_run::artifact::Maker::Wasmtime
};

/// [`precompile_key`] of a compiler stage's image ([`precompile_stage`]).
pub fn stage_key(metered: bool) -> Result<Hash128, String> {
    stage_engine(1, metered).map(|engine| crate::code_cache::salt(&engine.engine))
}

/// Compiles a release image, without the function cache.
pub fn precompile(wasm: &[u8], jobs: usize, epochs: bool) -> Result<Vec<u8>, String> {
    precompile_on(&engine(jobs, epochs)?, wasm, jobs)
}

/// Compiles the image of a compiler stage, which [`crate::Stage::load`]
/// loads. Its code counts the instructions it runs when `metered`
/// (`EngineConfig::metered`).
pub fn precompile_stage(wasm: &[u8], jobs: usize, metered: bool) -> Result<Vec<u8>, String> {
    precompile_on(&stage_engine(jobs, metered)?, wasm, jobs)
}

/// The image of stage `name` that folder `dir` keeps, of `wasm`, for the
/// tests: every test process that has the same module maps one file. When it
/// is missing the first process makes it, on every core, and the others wait.
/// It takes the machine code of each function that did not change since the
/// last image of `name` there, as [`precompile_reusing`] does, and replaces
/// that image.
///
/// cost: one engine and one look at the file; for a new module, 46 s of
/// processor time for the three stages of a build, and after an edit of one
/// function 3 s on 4 cores, the translation of each function and the hash of
/// it (dev profile, 2026-12-26).
pub fn kept_stage(dir: &Path, name: &str, wasm: &[u8]) -> Result<PathBuf, String> {
    let jobs = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let engine = stage_engine_with(jobs, false, true)?;
    let salt = crate::code_cache::salt(&engine.engine);
    let mut key = hd_base::StableHasher::new("kept-stage-v1");
    key.hash(salt);
    key.hash(hd_base::hash128(wasm));
    let key = key.finish();
    let file = format!("{name}-{:032x}.cwasm", key.0);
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
        let (packs, engine, name) = (&*packs, &engine.engine, name.as_bytes());
        crate::code_cache::precompile_with(packs, engine, salt, name, wasm, jobs)
            .0
            .map_err(|e| format!("{e:#}"))?
    } else {
        precompile_on(&engine, wasm, jobs)?
    };
    let image = hd_run::artifact::encode(image, wasm, key, MAKER)?;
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
        if of_name && old.ends_with(".cwasm") && old != *file {
            let _ = std::fs::remove_file(dir.join(&*old));
        }
    }
    Ok(path)
}

fn precompile_on(engine: &WasmtimeEngine, wasm: &[u8], jobs: usize) -> Result<Vec<u8>, String> {
    let _trace = hd_base::trace::span("phase", || {
        format!("wasmtime precompile Speed Yes jobs={jobs}")
    });
    crate::code_cache::with_compiler_pool(jobs, || engine.engine.precompile_module(wasm))
        .map_err(|e| format!("{e:#}"))
}

/// [`precompile`] that reuses the machine code of each function whose
/// CLIF the last build of `artifact` (its output path) compiled too, from
/// the installed code cache (#2826); without one, [`precompile`]. The
/// image is the same either way.
pub fn precompile_reusing(
    wasm: &[u8],
    jobs: usize,
    artifact: &[u8],
    epochs: bool,
) -> Result<Vec<u8>, String> {
    let Some(packs) = crate::code_cache::installed() else {
        return precompile(wasm, jobs, epochs);
    };
    let engine = engine_with(jobs, true, epochs)?;
    let salt = crate::code_cache::salt(&engine.engine);
    let span = hd_base::trace::span("phase", || {
        format!("wasmtime precompile Speed Yes jobs={jobs}")
    });
    let (image, stats) =
        crate::code_cache::precompile_with(&*packs, &engine.engine, salt, artifact, wasm, jobs);
    drop(span);
    drop(hd_base::trace::span("phase", || {
        format!(
            "wasmtime precompile: compiled {}, reused {}",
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
pub unsafe fn load(native: &Native) -> Result<(WasmtimeEngine, Module), String> {
    // An image is a plain run's, or has epoch checks; wasmtime refuses it
    // in the other's engine, so the second engine is made only for an
    // image with them.
    // SAFETY: the caller's contract.
    unsafe { load_on(native, &[|| engine(1, false), || engine(1, true)]) }
}

/// Loads the image of a compiler stage ([`precompile_stage`]).
///
/// # Safety
/// As [`load`].
pub(crate) unsafe fn load_stage(native: &Native) -> Result<(WasmtimeEngine, Module), String> {
    // SAFETY: the caller's contract.
    unsafe {
        load_on(
            native,
            &[|| stage_engine(1, false), || stage_engine(1, true)],
        )
    }
}

/// Loads `native` on the first of `engines` that takes it.
///
/// # Safety
/// As [`load`].
unsafe fn load_on(
    native: &Native,
    engines: &[fn() -> Result<WasmtimeEngine, String>],
) -> Result<(WasmtimeEngine, Module), String> {
    crate::host::start_clock();
    let _trace = hd_base::trace::span("phase", || "wasmtime deserialize native image".into());
    let mut first = None;
    let mut loaded = None;
    for engine in engines {
        let engine = engine()?;
        // SAFETY: the caller chose this native-code artifact, or hd produced
        // it. The open handle is the same file that supplied its metadata;
        // build/install publish new files instead of rewriting mapped images.
        match unsafe { wasmtime::Module::deserialize_open_file(&engine.engine, native.file()?) } {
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
    let package = engine.package(&native.metadata).map_err(|e| match e {
        LoadError::NotHd(message) | LoadError::Engine(message) => message,
    })?;
    let module = Module(
        Arc::new(module),
        crate::checked_report::Report::read(&native.metadata),
        package,
    );
    Ok((engine, module))
}

/// The module `image` holds, or `None` when this engine cannot run it
/// (another wasmtime, target or setting), which is a miss.
#[must_use]
pub fn load_image(engine: &wasmtime::Engine, image: &[u8]) -> Option<wasmtime::Module> {
    let _trace = hd_base::trace::span("phase", || "wasmtime load image".into());
    // SAFETY: `image` is `Module::serialize` output that hd wrote to a
    // private entry of its compiled cache: owner-only, read only when the
    // reader owns it alone, with its key in the header and a checksum over
    // its bytes (`code_cache::Packs`), the rules its function packs of
    // native code already follow. wasmtime checks that the image fits
    // `engine` before it maps any code.
    unsafe { wasmtime::Module::deserialize(engine, image) }.ok()
}

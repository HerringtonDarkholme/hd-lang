//! The native-image boundary authorized by #2385: hd loads an artifact
//! the user selected, an artifact its build/install command produced, or
//! the image of a module hd built itself that it keeps in its compiled
//! cache (`code_cache::compile_image`).

use std::sync::Arc;

use hd_base::Hash128;
use hd_run::{LoadError, artifact::Native};

use crate::{EngineConfig, Module, RuntimeProfile, WasmtimeEngine};

pub(crate) fn engine(jobs: usize, epochs: bool) -> Result<WasmtimeEngine, String> {
    engine_with(jobs, false, epochs)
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
    engine_of(jobs, reuse, epochs, false)
}

fn engine_of(
    jobs: usize,
    reuse: bool,
    epochs: bool,
    metered: bool,
) -> Result<WasmtimeEngine, String> {
    let mut config = EngineConfig::pipeline(hd_base::OptLevel::Optimized);
    config.compilation_jobs = jobs;
    config.epochs = epochs;
    config.metered = metered;
    let mut options = crate::engine::wasmtime_config(config);
    options.compiler_inlining(wasmtime::Inlining::No);
    if reuse {
        crate::code_cache::configure_release(&mut options).map_err(|e| format!("{e:#}"))?;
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

/// [`precompile_key`] of a stage's image, whose code counts the
/// instructions it runs when `metered` (`EngineConfig::metered`).
pub fn stage_key(metered: bool) -> Result<Hash128, String> {
    let engine = engine_of(1, false, false, metered)?;
    Ok(crate::code_cache::salt(&engine.engine))
}

/// Compiles a release image, without the function cache.
pub fn precompile(wasm: &[u8], jobs: usize, epochs: bool) -> Result<Vec<u8>, String> {
    precompile_on(&engine(jobs, epochs)?, wasm, jobs)
}

/// [`precompile`] for a stage's image, of [`stage_key`]'s choice.
pub fn precompile_stage(wasm: &[u8], jobs: usize, metered: bool) -> Result<Vec<u8>, String> {
    precompile_on(&engine_of(jobs, false, false, metered)?, wasm, jobs)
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
    crate::host::start_clock();
    let _trace = hd_base::trace::span("phase", || "wasmtime deserialize native image".into());
    // An image is a plain run's, or has epoch checks, or is a stage's that
    // counts its work; wasmtime refuses it in another's engine, so the
    // second and third engines are made only for an image with them.
    let mut first = None;
    let mut loaded = None;
    for (epochs, metered) in [(false, false), (true, false), (false, true)] {
        let engine = engine_of(1, false, epochs, metered)?;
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

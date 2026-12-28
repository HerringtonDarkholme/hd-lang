//! The wasmtime engine behind `--engine wasmtime`, built with the
//! `wasmtime` feature. `no_wasmtime.rs` has the same items for a build
//! without it; `engine.rs` picks one and holds the rest of engine
//! selection.

use hd_run::{HostSetup, RunEnd};

/// Why this build lacks the engine: nothing, it has it.
pub(crate) const UNAVAILABLE: Option<&str> = None;

/// The selected C libraries as the Wasmtime host takes them.
pub(crate) fn libraries(c: &[crate::node::CLibrary]) -> Vec<hd_run_wasmtime::native::c::Library> {
    c.iter()
        .map(|l| hd_run_wasmtime::native::c::Library {
            module: l.module.clone(),
            path: l.path.clone(),
            name: l.name.clone(),
            package: l.package.clone(),
            triple: l.triple.clone(),
        })
        .collect()
}

/// The code cache of this command's wasmtime engines
/// (`docs/compiler/engines-and-test-runner.md` §18.2): compiled functions
/// kept in the compiled cache, under its cap, while the value lives. An
/// engine made after it reuses the functions an earlier run compiled.
pub(crate) fn code_cache() -> Option<hd_run_wasmtime::CodeCache> {
    hd_run_wasmtime::install_code_cache(crate::native_code())
}

/// A session of a REPL on this process's own streams, which the program `hd`
/// shares.
pub(crate) fn session() -> Result<hd_run_wasmtime::WasmtimeSession, String> {
    let setup = HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: String::new(),
    };
    let config = hd_run_wasmtime::EngineConfig::pipeline(hd_driver::OptLevel::Dev);
    let engine = hd_run_wasmtime::WasmtimeEngine::new(config)?;
    let journal = hd_stages::durable::session::lazy(crate::selfhost::start_durable);
    let session = engine.session(&setup, hd_run_wasmtime::HostIo::process(), journal);
    session.map_err(|error| match error {
        hd_run::StartError::Refused(message) | hd_run::StartError::Engine(message) => message,
    })
}

/// Runs a built program to its end with the process's standard streams.
/// An unhandled Ctrl-C ends `hd` by its signal (`cli.cancel.kill`), so
/// the run sets no interrupt, and its code has no epoch checks unless its
/// time limit or sampling needs them. The C providers `c` are bound before
/// the guest starts (`hd_run_wasmtime::RunOptions::c`).
#[allow(unsafe_code)]
pub(crate) fn run(
    level: hd_driver::OptLevel,
    image: hd_run::artifact::Image<'_>,
    host: &HostSetup,
    c: &[crate::node::CLibrary],
    sampling: Option<&std::path::Path>,
    durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    let _code = match image {
        hd_run::artifact::Image::Wasm(_) => code_cache(),
        hd_run::artifact::Image::Native(_) => None,
    };
    let mut config =
        hd_run_wasmtime::EngineConfig::run(level, host.limits.wall_ms, sampling.is_some());
    config.compilation_jobs = crate::default_jobs();
    let _configured = hd_base::trace::span("engine", || {
        format!("wasmtime OptLevel::{:?}", config.cranelift_opt)
    });
    let io = hd_run_wasmtime::HostIo::process();
    let libraries = libraries(c);
    let module = match image {
        hd_run::artifact::Image::Wasm(wasm) => wasm,
        hd_run::artifact::Image::Native(native) => &native.metadata,
    };
    let named = |profile: Vec<u8>| crate::report::name_profile(module, &profile);
    let options = hd_run_wasmtime::RunOptions {
        sample: sampling.map(|path| hd_run_wasmtime::Sample {
            path,
            named: &named,
        }),
        c: &libraries,
        engine: durable,
        ..Default::default()
    };
    match image {
        hd_run::artifact::Image::Wasm(wasm) => {
            hd_run_wasmtime::run_wasm(config, wasm, host, io, &options)
        }
        // SAFETY: the CLI only passes an explicitly selected native
        // artifact or its own build/install output, held open for this run.
        // Its writers publish replacements instead of modifying existing
        // mapped files; each library is one the root manifest consented to.
        hd_run::artifact::Image::Native(native) => unsafe {
            hd_run_wasmtime::run_native(native, host, io, &options)
        },
    }
}

pub(crate) fn native_key(epochs: bool) -> Result<hd_base::Hash128, String> {
    hd_run_wasmtime::precompile_key(epochs)
}
/// The image of a stage, which [`stage_runner`] loads; its code counts what it
/// runs when `metered`.
pub(crate) fn precompile_stage(wasm: &[u8], metered: bool) -> Result<Vec<u8>, String> {
    hd_run_wasmtime::precompile_stage(wasm, crate::default_jobs(), metered)
}
/// The key of a stage's image ([`precompile_stage`]).
pub(crate) fn stage_key(metered: bool) -> Result<hd_base::Hash128, String> {
    hd_run_wasmtime::stage_key(metered)
}
/// A build's release image (#2826): each function whose CLIF the last
/// build of `out` compiled too takes that build's machine code from the
/// code cache, so an edit recompiles only the functions it changed.
pub(crate) fn precompile_reusing(
    wasm: &[u8],
    out: &std::path::Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    let _code = code_cache();
    let artifact = out.as_os_str().as_encoded_bytes();
    hd_run_wasmtime::precompile_reusing(wasm, crate::default_jobs(), artifact, epochs)
}

/// The stack a test worker thread needs to host a guest.
pub(crate) fn worker_stack(level: hd_driver::OptLevel) -> usize {
    hd_run_wasmtime::thread_stack(&hd_run_wasmtime::EngineConfig::pipeline(level))
}

/// The runner of `images`; `unusable` hears why one cannot be made or loaded.
pub(crate) fn stage_runner(
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    let images = images.into_iter().map(|(program, image)| {
        let hash = image.hash;
        let file: hd_stages_wasmtime::File = Box::new(move || image.file());
        (program, hash, file)
    });
    std::sync::Arc::new(hd_stages_wasmtime::Stages::new(images.collect(), unusable))
}

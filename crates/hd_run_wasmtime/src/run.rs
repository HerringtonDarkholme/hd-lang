use std::path::Path;
use std::time::Duration;

use super::engine::{EngineConfig, WasmtimeEngine, thread_stack};
use crate::cancel::HostInterrupt;
use crate::host::HostIo;
use crate::profiles::RuntimeProfile;
use hd_run::{HostSetup, Instance, LoadError, RunEnd, StartError};

/// The streams and status of a run whose output a caller keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: u8,
}

/// A shared buffer that a run writes one stream to.
#[derive(Clone, Default)]
pub struct Shared(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Shared {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("poisoned"))?
            .extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Shared {
    #[must_use]
    pub fn take(&self) -> Vec<u8> {
        self.0
            .lock()
            .map_or_default(|mut v| std::mem::take(&mut *v))
    }
}

/// Runs `wasm` to its end on a thread of its own, with its standard
/// output and error kept and its standard input closed: what `hd run`
/// prints and its status, for tests and the conformance runner. `Err` is
/// a module wasmtime does not run (an import not on wasmtime yet, or a
/// module it rejects).
pub fn run_captured(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
) -> Result<Captured, String> {
    run_captured_with_profile(config, RuntimeProfile::Default, wasm, setup)
}

/// Runs a module with explicitly selected conformance fixture providers.
/// Standard streams are captured and standard input is closed.
pub fn run_captured_with_profile(
    config: EngineConfig,
    profile: RuntimeProfile,
    wasm: &[u8],
    setup: &HostSetup,
) -> Result<Captured, String> {
    capture(config, wasm, setup, profile, None).map(|(captured, _)| captured)
}

/// [`run_captured`], and the value of the module's exported `i32` global
/// `global` when the run ends, such as the `join!` child poll count
/// `hd.all_polls` (`crates/hd_wasm/DESIGN.md` §14.5).
pub fn run_captured_reading(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
    global: &str,
) -> Result<(Captured, Option<i32>), String> {
    capture(config, wasm, setup, RuntimeProfile::Default, Some(global))
}

fn capture(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
    profile: RuntimeProfile,
    read: Option<&str>,
) -> Result<(Captured, Option<i32>), String> {
    let (out, err) = (Shared::default(), Shared::default());
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
    };
    let options = RunOptions {
        profile,
        read,
        ..RunOptions::default()
    };
    let (outcome, value) = run_image(
        config,
        hd_run::artifact::Image::Wasm(wasm),
        setup,
        io,
        &options,
    )?;
    let mut stderr = err.take();
    let status = outcome.report(|text| stderr.extend_from_slice(text.as_bytes()))?;
    let captured = Captured {
        stdout: out.take(),
        stderr,
        status,
    };
    Ok((captured, value))
}

/// What a run adds to the plain one. `Default` is a plain run.
#[derive(Clone, Copy, Default)]
pub struct RunOptions<'a> {
    /// The conformance fixture providers to bind.
    pub profile: RuntimeProfile,
    /// An exported `i32` global to read when the run ends.
    pub read: Option<&'a str>,
    /// An embedder's cancel request (`req.entry.cancel`): while the program
    /// waits on the host it cancels its entry, and the next one, or the
    /// bound after that cancel, abandons it; while Wasm runs it stops it
    /// (`cancel.rs`).
    pub cancel: Option<(&'a HostInterrupt, Duration)>,
    /// Where to write Firefox guest samples.
    pub sample: Option<&'a Path>,
    /// The libraries of the module's C-bound root traits
    /// (`cli.host.c.file`): before the guest starts, each is opened, its
    /// entry symbol checked and its provider created, and the instance's
    /// close destroys it (`crate::native::c`).
    pub c: &'a [crate::native::c::Library],
    /// The durable engine that wraps the host (`engine.wrap(host)`): it
    /// sees every import call before the guest starts, and the run's end.
    pub engine: Option<&'a crate::host::Wrapped>,
    /// Makes the native providers of the module's other root traits, on the
    /// run's own thread (`cli.host.package.native-registration`).
    pub bindings: Option<&'a (dyn Fn() -> crate::native::Bindings + Sync)>,
    /// Whether the image is a program of hd itself, as a stage's is
    /// ([`crate::precompile_stage`]): `HD_PROFILE` asks about the user's
    /// program, so this one runs without that profiler.
    pub of_hd: bool,
}

/// How a run ended, and the global it was asked to read.
type Ran = (RunEnd, Option<i32>);

/// Runs `wasm` to its end on a thread with the stack it needs, its
/// standard streams on `io`. Returns the outcome and the Wasm frames of
/// the trap the run ended in, innermost first as function index and module
/// byte offset (empty when it ended any other way), which the caller
/// symbolizes through the module's line table (`flow.panic.report`).
pub fn run_wasm(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
) -> Result<RunEnd, String> {
    run_image(
        config,
        hd_run::artifact::Image::Wasm(wasm),
        setup,
        io,
        options,
    )
    .map(|(outcome, _)| outcome)
}

/// [`run_wasm`] for an explicitly selected native image, through the
/// ordinary host, cancellation and frame-reporting path, without Wasm
/// translation. `options.profile` is ignored.
///
/// # Safety
/// The image must be produced by a compatible native compiler and must
/// remain unchanged while its code is mapped. Each library of `options.c`
/// runs with the process's authority, which the app's root consent granted.
#[allow(unsafe_code)]
pub unsafe fn run_native(
    native: &hd_run::artifact::Native,
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
) -> Result<RunEnd, String> {
    run_image(
        EngineConfig::pipeline(hd_base::OptLevel::Optimized),
        hd_run::artifact::Image::Native(native),
        setup,
        io,
        options,
    )
    .map(|(outcome, _)| outcome)
}

#[allow(unsafe_code)]
fn run_image(
    config: EngineConfig,
    image: hd_run::artifact::Image<'_>,
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
) -> Result<Ran, String> {
    // A storage test's trace follows the run to its thread.
    let traced = crate::fs::durable::inherit();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("hd-wasmtime".into())
            .stack_size(thread_stack(&config))
            .spawn_scoped(scope, move || {
                traced();
                let (engine, module) = match image {
                    hd_run::artifact::Image::Wasm(wasm) => {
                        let engine = WasmtimeEngine::new_with_profile(config, options.profile)?;
                        let module = engine
                            .load(wasm, &hd_cache::MemoryStore::default())
                            .map_err(|e| match e {
                                LoadError::NotHd(m) | LoadError::Engine(m) => m,
                            })?;
                        (engine, module)
                    }
                    hd_run::artifact::Image::Native(native) => {
                        // SAFETY: Native reaches this private function only
                        // through the native entry points, whose callers guarantee the image.
                        unsafe {
                            if options.of_hd {
                                crate::precompiled::load_stage(native)?
                            } else {
                                crate::precompiled::load(native)?
                            }
                        }
                    }
                };
                let sampling = options
                    .sample
                    .map(|path| {
                        crate::sampling::Sampling::start(
                            &engine,
                            &module,
                            &setup.program,
                            path,
                            match image {
                                hd_run::artifact::Image::Wasm(wasm) => wasm,
                                hd_run::artifact::Image::Native(native) => &native.metadata,
                            },
                        )
                    })
                    .transpose()?;
                let started = engine.instantiate_run(
                    &module,
                    setup,
                    io,
                    options,
                    sampling
                        .as_ref()
                        .map(|sampling| std::sync::Arc::clone(&sampling.profiler)),
                );
                let mut inst = started.map_err(|e| match e {
                    StartError::Refused(m) | StartError::Engine(m) => m,
                })?;
                if let Some(engine) = options.engine {
                    inst.wrap(std::sync::Arc::clone(engine));
                    inst.resume_durable()?;
                }
                let outcome = match inst.init() {
                    RunEnd::Exit(0) => hd_run::drive(&mut inst, usize::MAX),
                    other => other,
                };
                if options.engine.is_some() {
                    inst.end_durable(&outcome)?;
                }
                if let Some(sampling) = sampling {
                    sampling.finish()?;
                }
                let value = options.read.and_then(|name| inst.global_i32(name));
                Ok((outcome, value))
            })
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "the wasmtime thread panicked".to_owned())?
    })
}

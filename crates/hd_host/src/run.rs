#[cfg(feature = "compiler")]
use std::path::Path;
use std::time::Duration;

use super::engine::EngineConfig;
#[cfg(feature = "compiler")]
use super::engine::{NativeEngine, thread_stack};
use crate::cancel::HostInterrupt;
use crate::host::HostIo;
use crate::profiles::RuntimeProfile;
#[cfg(feature = "compiler")]
use hd_run::LoadError;
use hd_run::{HostSetup, Instance, RunEnd, StartError};

/// The streams and status of a run whose output a caller keeps.
#[cfg(feature = "compiler")]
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
/// a module `native` does not run (an import not on `native` yet, or a
/// module it rejects).
#[cfg(feature = "compiler")]
pub fn run_captured(
    config: EngineConfig,
    wasm: &[u8],
    setup: &HostSetup,
) -> Result<Captured, String> {
    run_captured_with_profile(config, RuntimeProfile::Default, wasm, setup)
}

/// Runs a module with explicitly selected conformance fixture providers.
/// Standard streams are captured and standard input is closed.
#[cfg(feature = "compiler")]
pub fn run_captured_with_profile(
    config: EngineConfig,
    profile: RuntimeProfile,
    wasm: &[u8],
    setup: &HostSetup,
) -> Result<Captured, String> {
    let (out, err) = (Shared::default(), Shared::default());
    let io = HostIo {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        input: None,
        process: false,
    };
    let options = RunOptions {
        profile,
        ..RunOptions::default()
    };
    let outcome = run_wasm(config, wasm, setup, io, &options)?;
    let mut stderr = err.take();
    let status = outcome.report(|text| stderr.extend_from_slice(text.as_bytes()))?;
    Ok(Captured {
        stdout: out.take(),
        stderr,
        status,
    })
}

/// What a run adds to the plain one. `Default` is a plain run.
/// Where to write the Firefox samples of a run, and what names the functions
/// in their text, which has each by its place among those with a body.
#[cfg(feature = "compiler")]
#[derive(Clone, Copy)]
pub struct Sample<'a> {
    pub path: &'a Path,
    pub named: &'a (dyn Fn(Vec<u8>) -> Result<Vec<u8>, String> + Sync),
}

#[derive(Clone, Copy, Default)]
pub struct RunOptions<'a> {
    /// The conformance fixture providers to bind.
    pub profile: RuntimeProfile,
    /// An embedder's cancel request (`req.entry.cancel`): while the program
    /// waits on the host it cancels its entry, and the next one, or the
    /// bound after that cancel, abandons it; while Wasm runs it stops it
    /// (`cancel.rs`).
    pub cancel: Option<(&'a HostInterrupt, Duration)>,
    #[cfg(feature = "compiler")]
    pub sample: Option<Sample<'a>>,
    /// The providers of `Http`, `HttpServer` and `Net`; all, unless the
    /// executable is one without them (`network.rs`).
    pub network: crate::Network,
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
    /// What names the program over its edits, if anything does: a run then
    /// compiles only the functions that changed since the last run of that
    /// name (`code_cache.rs`).
    pub program: Option<hd_base::Hash128>,
    /// Whether the image is a program of hd itself, as a stage's is
    /// ([`crate::precompile_stage`]): `HD_PROFILE` asks about the user's
    /// program, so this one runs without that profiler.
    pub of_hd: bool,
    /// The calls of another instance, if this run serves them (`served.rs`).
    #[cfg(unix)]
    pub serving: Option<&'a std::sync::Arc<crate::served::Shared>>,
}

/// Runs `wasm` to its end on a thread with the stack it needs, its
/// standard streams on `io`. Returns the outcome and the Wasm frames of
/// the trap the run ended in, innermost first as function index and module
/// byte offset (empty when it ended any other way), which the caller
/// symbolizes through the module's line table (`flow.panic.report`).
#[cfg(feature = "compiler")]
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
        false,
    )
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
        EngineConfig::default(),
        hd_run::artifact::Image::Native(native),
        setup,
        io,
        options,
        false,
    )
}

/// [`run_native`] for a single-shot process (`standalone::runtime_main`) that
/// exits immediately once the run ends: runs every host drop (stdout/stderr
/// flush, open files, temp dirs, child groups, C handles) while leaving guest
/// VM `munmap`s to OS process teardown.
///
/// # Safety
/// Same as [`run_native`].
#[allow(unsafe_code)]
pub(crate) unsafe fn run_native_for_exit(
    native: &hd_run::artifact::Native,
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
) -> Result<RunEnd, String> {
    run_image(
        EngineConfig::default(),
        hd_run::artifact::Image::Native(native),
        setup,
        io,
        options,
        true,
    )
}

#[allow(unsafe_code)]
fn run_image(
    config: EngineConfig,
    image: hd_run::artifact::Image<'_>,
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
    process_exit: bool,
) -> Result<RunEnd, String> {
    // An image's code runs on a stack that the engine maps, so its run needs no
    // thread of its own, which costs a stack, its thread-local storage and a
    // segment of the allocator.
    if matches!(image, hd_run::artifact::Image::Native(_)) {
        return caught(|| run_image_here(config, image, setup, io, options, process_exit));
    }
    #[cfg(not(feature = "compiler"))]
    {
        let _ = (config, setup, io, options);
        Err("runtime-only host cannot compile Wasm".into())
    }
    #[cfg(feature = "compiler")]
    {
        // A storage test's trace follows the run to its thread.
        let traced = crate::fs::durable::inherit();
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("hd-program".into())
                .stack_size(thread_stack(&config))
                .spawn_scoped(scope, move || {
                    traced();
                    caught(|| run_image_here(config, image, setup, io, options, process_exit))
                })
                .map_err(|e| e.to_string())?
                .join()
                .unwrap_or_else(|_| Err(PANICKED.to_owned()))
        })
    }
}

/// What a run says that a panic of the engine or the host ended.
pub const PANICKED: &str = "the engine panicked";

/// What `run` gives, or that it panicked: the caller has its own work to end.
pub fn caught(run: impl FnOnce() -> Result<RunEnd, String>) -> Result<RunEnd, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| Err(PANICKED.to_owned()))
}

#[allow(unsafe_code)]
fn run_image_here(
    config: EngineConfig,
    image: hd_run::artifact::Image<'_>,
    setup: &HostSetup,
    io: HostIo,
    options: &RunOptions<'_>,
    process_exit: bool,
) -> Result<RunEnd, String> {
    let (engine, module) = match image {
        #[cfg(feature = "compiler")]
        hd_run::artifact::Image::Wasm(wasm) | hd_run::artifact::Image::Linked(wasm) => {
            let engine = NativeEngine::new_with_profile(config, options.profile)?;
            let module = engine.load_of(options.program, wasm).map_err(|e| match e {
                LoadError::NotHd(m) | LoadError::Engine(m) => m,
            })?;
            (engine, module)
        }
        #[cfg(not(feature = "compiler"))]
        hd_run::artifact::Image::Wasm(_) | hd_run::artifact::Image::Linked(_) => {
            let _ = config;
            return Err("runtime-only host cannot compile Wasm".into());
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
    #[cfg(feature = "compiler")]
    let sampling = options
        .sample
        .map(|sample| crate::sampling::Sampling::start(&engine, &module, &setup.program, sample))
        .transpose()?;
    let started = engine.instantiate_run(
        &module,
        setup,
        io,
        options,
        #[cfg(feature = "compiler")]
        sampling
            .as_ref()
            .map(|sampling| std::sync::Arc::clone(&sampling.profiler)),
    );
    let mut inst = started.map_err(|e| match e {
        StartError::Refused(m) | StartError::Engine(m) => m,
    })?;
    if options.engine.is_some() {
        inst.resume_durable()?;
    }
    let outcome = match inst.init() {
        RunEnd::Exit(0) => hd_run::drive(&mut inst, usize::MAX),
        other => other,
    };
    if options.engine.is_some() {
        inst.end_durable(&outcome)?;
    }
    #[cfg(feature = "compiler")]
    if let Some(sampling) = sampling {
        sampling.finish()?;
    }
    if process_exit && !matches!(outcome, RunEnd::Panic { .. }) {
        inst.finish_for_exit();
        std::mem::forget((engine, module));
    }
    Ok(outcome)
}

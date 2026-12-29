//! An engine in this process, over the host `host`: Wasmtime's or that of hd's
//! own engine, which are the same sources (`crates/hd_run_native`). So
//! `engine.rs` has this file as a module for each. `absent.rs` has the same
//! items for a build without one.

use hd_run::{HostSetup, RunEnd};

use super::{NAME, host};

/// The selected C libraries as the host takes them.
pub(crate) fn libraries(c: &[crate::node::CLibrary]) -> Vec<host::native::c::Library> {
    c.iter()
        .map(|l| host::native::c::Library {
            module: l.module.clone(),
            path: l.path.clone(),
            name: l.name.clone(),
            package: l.package.clone(),
            triple: l.triple.clone(),
        })
        .collect()
}

/// The code cache of this command's engines in this process
/// (`docs/compiler/engines-and-test-runner.md` §18.2): compiled functions
/// kept in the compiled cache, under its cap, while the value lives. An
/// engine made after it reuses the functions an earlier run compiled.
pub(crate) fn code_cache() -> Option<host::CodeCache> {
    host::install_code_cache(crate::native_code())
}

/// Runs a built program to its end with the process's standard streams.
/// An unhandled Ctrl-C ends `hd` by its signal (`cli.cancel.kill`), so
/// the run sets no interrupt, and its code has no epoch checks unless its
/// time limit or sampling needs them. The C providers `c` are bound before
/// the guest starts (`host::RunOptions::c`).
#[allow(unsafe_code)]
pub(in crate::engine) fn run(
    level: hd_driver::OptLevel,
    image: hd_run::artifact::Image<'_>,
    host: &HostSetup,
    c: &[crate::node::CLibrary],
    sampling: Option<&std::path::Path>,
    durable: Option<&crate::engine::DurableEngine>,
) -> Result<RunEnd, String> {
    let _code = match image {
        hd_run::artifact::Image::Wasm(_) => code_cache(),
        hd_run::artifact::Image::Native(_) => None,
    };
    let mut config = host::EngineConfig::run(level, host.limits.wall_ms, sampling.is_some());
    config.compilation_jobs = crate::default_jobs();
    let _configured = hd_base::trace::span("engine", || {
        format!("{NAME} OptLevel::{:?}", config.cranelift_opt)
    });
    let io = host::HostIo::process();
    let libraries = libraries(c);
    let module = match image {
        hd_run::artifact::Image::Wasm(wasm) => wasm,
        hd_run::artifact::Image::Native(native) => &native.metadata,
    };
    let named = |profile: Vec<u8>| crate::report::name_profile(module, &profile);
    let options = host::RunOptions {
        sample: sampling.map(|path| host::Sample {
            path,
            named: &named,
        }),
        c: &libraries,
        engine: durable,
        ..Default::default()
    };
    match image {
        hd_run::artifact::Image::Wasm(wasm) => host::run_wasm(config, wasm, host, io, &options),
        // SAFETY: the CLI only passes an explicitly selected native
        // artifact or its own build/install output, held open for this run.
        // Its writers publish replacements instead of modifying existing
        // mapped files; each library is one the root manifest consented to.
        hd_run::artifact::Image::Native(native) => unsafe {
            host::run_native(native, host, io, &options)
        },
    }
}

pub(in crate::engine) fn native_key(epochs: bool) -> Result<hd_base::Hash128, String> {
    host::precompile_key(epochs)
}

/// A build's release image (#2826): each function whose CLIF the last
/// build of `out` compiled too takes that build's machine code from the
/// code cache, so an edit recompiles only the functions it changed.
pub(in crate::engine) fn precompile_reusing(
    wasm: &[u8],
    out: &std::path::Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    let _code = code_cache();
    let artifact = out.as_os_str().as_encoded_bytes();
    host::precompile_reusing(wasm, crate::default_jobs(), artifact, epochs)
}

/// The stack a test worker thread needs to host a guest.
pub(crate) fn worker_stack(level: hd_driver::OptLevel) -> usize {
    host::thread_stack(&host::EngineConfig::pipeline(level))
}

/// A session of a REPL on this process's own streams, which the program `hd`
/// shares.
pub(in crate::engine) fn session() -> Result<Box<dyn crate::engine::Session>, String> {
    let setup = HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: String::new(),
    };
    // Before the engine, so that its inputs reuse earlier runs' functions.
    let code = code_cache();
    let config = host::EngineConfig::pipeline(hd_driver::OptLevel::Dev);
    let engine = host::WasmtimeEngine::new(config)?;
    let journal = hd_stages::durable::session::lazy(crate::selfhost::start_durable);
    let session = engine.session(&setup, host::HostIo::process(), journal);
    let session = session.map_err(|error| match error {
        hd_run::StartError::Refused(message) | hd_run::StartError::Engine(message) => message,
    })?;
    Ok(Box::new(Live {
        session,
        _code: code,
    }))
}

/// A session, and the code cache its inputs share with earlier runs, which goes
/// after it.
struct Live {
    session: host::WasmtimeSession,
    _code: Option<host::CodeCache>,
}

impl crate::engine::Stopper for host::Stopper {
    fn stop(&self) {
        self.stop();
    }

    fn clear(&self) {
        self.clear();
    }
}

impl crate::engine::Session for Live {
    fn stopper(&self) -> std::sync::Arc<dyn crate::engine::Stopper> {
        std::sync::Arc::new(self.session.stopper())
    }

    fn run(
        &mut self,
        wasm: &[u8],
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<crate::engine::Ran, String> {
        let ran = self.session.run(wasm, sources, live)?;
        Ok(crate::engine::Ran {
            kept: ran.kept,
            skipped: ran.skipped,
            dropped: ran.dropped,
            reason: ran.reason,
            live: ran.live,
        })
    }

    fn clear(&mut self) -> Result<(), String> {
        self.session.clear()
    }

    fn recording(&self) -> bool {
        self.session.journal().is_some()
    }

    fn take_journal_notice(&mut self) -> bool {
        self.session.take_journal_notice()
    }
}

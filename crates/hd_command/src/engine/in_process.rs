//! The engine in this process. `absent.rs` has the same items for a build
//! without it.

use hd_host as host;
use hd_run::{HostSetup, RunEnd};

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

/// Runs a built program to its end with the process's standard streams.
/// An unhandled Ctrl-C ends `hd` by its signal (`cli.cancel.kill`), so
/// the run sets no interrupt, and its code has no epoch checks unless its
/// time limit or sampling needs them. The C providers `c` are bound before
/// the guest starts (`host::RunOptions::c`).
#[allow(unsafe_code)]
pub(super) fn run(
    module: &crate::asked::build::Module,
    host: &HostSetup,
    c: &[crate::node::CLibrary],
    sampling: Option<&std::path::Path>,
    durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    let native = module.native()?;
    let io = host::HostIo::process();
    let libraries = libraries(c);
    let options = host::RunOptions {
        sample: sampling,
        c: &libraries,
        engine: durable,
        ..Default::default()
    };
    // SAFETY: the CLI only passes an explicitly selected native
    // artifact or its own build/install output, held open for this run.
    // Its writers publish replacements instead of modifying existing
    // mapped files; each library is one the root manifest consented to.
    unsafe { host::run_native(native, host, io, &options) }
}

pub(crate) fn native_key(epochs: bool) -> Result<hd_base::Hash128, String> {
    host::precompile_key(epochs)
}

/// What the program `hd` needs to know of this engine to make images for it: whether
/// the processor is an `AArch64`, the size of a page, and what an image names as its
/// engine, without and with epoch checks (`pkg.native.compile.Asked`).
pub(crate) fn target() -> Result<Vec<u8>, String> {
    let mut out = hd_base::wire::Writer::default();
    out.u8(u8::from(cfg!(target_arch = "aarch64")));
    out.u64(host::page_size() as u64);
    out.u64(host::compatibility(false)?);
    out.u64(host::compatibility(true)?);
    Ok(out.bytes)
}

/// The machine code that earlier commands left under `key`, which only this user can
/// write: 0 where none is kept, 1 where there is none yet, or 2 and the entry.
///
/// cost: one read of a file.
pub(crate) fn code(key: hd_base::Hash128) -> Vec<u8> {
    let Some(store) = host::PrivateCode::of(crate::native_code()) else {
        return vec![0];
    };
    match store.read(&key) {
        None => vec![1],
        Some(entry) => [&[2], &entry[..]].concat(),
    }
}

/// Keeps `entry` as [`code`] of `key`, beside what the command does next.
pub(crate) fn keep_code(key: hd_base::Hash128, entry: Vec<u8>) {
    crate::behind(move || {
        if let Some(store) = host::PrivateCode::of(crate::native_code()) {
            store.write(&key, &entry);
        }
    });
}

/// What the program `hd` needs to know of this one to find a runtime and to tell which
/// an executable has (`selfhost/src/unified/executables.hd`): the folder of a checkout's
/// builds, if `hd` is of one, and the hash of each image of [`own_images`].
pub(crate) fn own_programs() -> Result<Vec<u8>, String> {
    let builds = hd_program::DEV_PROGRAMS
        .and_then(|stages| std::path::Path::new(stages).parent())
        .map(std::path::Path::to_string_lossy);
    let mut images = vec![crate::selfhost::programs()?.hash(hd_program::FRAMES)?];
    #[cfg(unix)]
    images.push(super::served::key()?);
    let mut out = hd_base::wire::Writer::default();
    crate::asked::put_text(&mut out, builds.as_deref());
    out.len_of(&images);
    for image in images {
        out.hash(image);
    }
    Ok(out.bytes)
}

/// The files of the images that an executable gets beside its program's: the one that names
/// a panic's frames, and if `served` the one that serves its system calls.
pub(crate) fn own_images(served: bool) -> Result<Vec<u8>, String> {
    let mut out = hd_base::wire::Writer::default();
    out.str(&crate::selfhost::frames_image()?.to_string_lossy());
    #[cfg(unix)]
    let serving = served.then(super::served::image).transpose()?;
    #[cfg(not(unix))]
    let serving = served.then(std::path::PathBuf::new);
    crate::asked::put_text(
        &mut out,
        serving
            .as_deref()
            .map(std::path::Path::to_string_lossy)
            .as_deref(),
    );
    Ok(out.bytes)
}

/// Opens the embedded native image inside an existing standalone executable.
pub(crate) fn open_standalone(path: &std::path::Path) -> Result<hd_run::artifact::Native, String> {
    host::standalone::open_embedded(path)
        .map(|embedded| embedded.native)
        .map_err(|e| e.to_string())
}

/// Opens the embedded native image and its baked `(config_key, stub_key)` from
/// an existing standalone executable for `hd build` freshness checking.
pub(crate) fn open_standalone_keys(
    path: &std::path::Path,
) -> Result<(hd_run::artifact::Native, hd_base::Hash128, hd_base::Hash128), String> {
    let embedded = host::standalone::open_embedded(path).map_err(|e| e.to_string())?;
    Ok((
        embedded.native,
        embedded.config.config_key,
        embedded.config.stub_key,
    ))
}

/// The first word of an `hd` that only runs a pack, the file that the next one names: a
/// program that a test starts (`selfhost/src/command/test_run.hd`).
const RUN_PACK: &str = "--run-pack";

/// Runs the pack that this process was started for, if it was for one.
pub(crate) fn packed() -> Option<std::process::ExitCode> {
    let mut words = std::env::args_os().skip(1);
    if words.next()? != RUN_PACK {
        return None;
    }
    let path = std::path::PathBuf::from(words.next()?);
    let args = words.map(|word| word.to_string_lossy().into_owned());
    Some(host::standalone::run_packed(&path, args.collect()))
}

/// The stack a test worker thread needs to host a guest.
pub(crate) fn worker_stack() -> usize {
    host::thread_stack(&host::EngineConfig::default())
}

struct Live(host::NativeSession);

/// A session of a REPL on this process's own streams, which the program `hd`
/// shares.
pub(super) fn session(
    records: hd_run::journal::SharedStage,
) -> Result<Box<dyn super::Session>, String> {
    let setup = HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: String::new(),
    };
    let engine = host::NativeEngine::new(host::EngineConfig {
        linked: true,
        ..host::EngineConfig::default()
    })?;
    let session = engine.session(&setup, host::HostIo::process(), records);
    let session = session.map_err(|error| match error {
        hd_run::StartError::Refused(message) | hd_run::StartError::Engine(message) => message,
    })?;
    Ok(Box::new(Live(session)))
}

impl super::Stop for host::Stopper {
    fn stop(&self) {
        self.stop();
    }

    fn clear(&self) {
        self.clear();
    }
}

#[allow(unsafe_code)]
impl super::Session for Live {
    fn stopper(&self) -> std::sync::Arc<dyn super::Stop> {
        std::sync::Arc::new(self.0.stopper())
    }

    fn run(
        &mut self,
        native: &hd_run::artifact::Native,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<host::Ran, String> {
        // SAFETY: the image is one that the program `hd` made in this process.
        unsafe { self.0.run_image(native, sources, live) }
    }

    fn clear(&mut self) -> Result<(), String> {
        self.0.clear()
    }

    fn recording(&self) -> bool {
        self.0.journal().is_some()
    }

    fn take_journal_notice(&mut self) -> bool {
        self.0.take_journal_notice()
    }
}

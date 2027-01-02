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
pub(super) fn run(
    module: &crate::asked::build::Module,
    host: &HostSetup,
    c: &[crate::node::CLibrary],
    sampling: Option<&std::path::Path>,
    durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    let image = module.image();
    let io = host::HostIo::process();
    let libraries = libraries(c);
    let options = host::RunOptions {
        sample: sampling,
        c: &libraries,
        engine: durable,
        program: module.program,
        ..Default::default()
    };
    match image {
        hd_run::artifact::Image::Wasm(wasm) | hd_run::artifact::Image::Linked(wasm) => {
            let _code = code_cache();
            let mut config = host::EngineConfig::run(host.limits.wall_ms, sampling.is_some());
            config.compilation_jobs = crate::default_jobs();
            config.linked = matches!(image, hd_run::artifact::Image::Linked(_));
            host::run_wasm(config, wasm, host, io, &options)
        }
        // SAFETY: the CLI only passes an explicitly selected native
        // artifact or its own build/install output, held open for this run.
        // Its writers publish replacements instead of modifying existing
        // mapped files; each library is one the root manifest consented to.
        hd_run::artifact::Image::Native(native) => unsafe {
            host::run_native(native, host, io, &options)
        },
    }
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
    let Some(store) = host::private_code(crate::native_code()) else {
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
        if let Some(store) = host::private_code(crate::native_code()) {
            store.write(&key, &entry);
        }
    });
}

/// Locates the prebuilt runtime stub `name` ([`host::standalone::runtime_name`])
/// beside `hd`, via `HD_RUNTIME`, or in a checkout's
/// `target/{runtime,dist,release,debug}/`.
fn runtime_stub(name: &str) -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(std::path::Path::parent);
    if let Some(found) = host::standalone::find_runtime_stub(exe_dir, name)? {
        return Ok(found);
    }
    if let Some(dev_stages) = hd_program::DEV_PROGRAMS
        && let Some(target_dir) = std::path::Path::new(dev_stages).parent()
    {
        let suffix = std::env::consts::EXE_SUFFIX;
        // `hd_host`'s own binaries, which have no compiler in them.
        let min = name.replacen("hd-runtime", "hd-runtime-min", 1);
        let names = [format!("{name}{suffix}"), format!("{min}{suffix}")];
        for profile in ["runtime", "dist", "release", "debug"] {
            for name in &names {
                let candidate = target_dir.join(profile).join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(format!(
        "cannot find {name} stub for standalone executable; install a complete hd release, \
         build it with `cargo build -p hd_command --bin {name}`, \
         or set HD_RUNTIME"
    ))
}

/// Identity of the standalone packaging inputs (both runtime stubs, the `frames`
/// panic stage and the program that serves system calls) folded into an executable's incremental cache key. Which of the
/// stubs an executable has follows from its program, which has a key of its own.
pub(crate) fn standalone_key() -> Result<hd_base::Hash128, String> {
    let mut h = hd_base::StableHasher::new("standalone-stub-v4");
    h.hash(crate::selfhost::programs()?.hash(hd_program::FRAMES)?);
    #[cfg(unix)]
    h.hash(super::served::key()?);
    for name in [host::standalone::RUNTIME, host::standalone::RUNTIME_OFFLINE] {
        let stub = runtime_stub(name)?;
        let meta = std::fs::metadata(&stub).map_err(|e| format!("{}: {e}", stub.display()))?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_nanos());
        h.u64(meta.len());
        h.bytes(&mtime.to_le_bytes());
    }
    Ok(h.finish())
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

/// Packages `native_bytes` with the runtime stub that its imports need, baked grants,
/// C-provider libraries, precomputed `cli.cap.total.refuse` message, the
/// lazily-loaded `frames` panic line-table stage image, and the program that serves
/// its system calls if it may not call the system itself.
pub(crate) fn package_standalone(
    native_bytes: &[u8],
    program: String,
    grants: hd_run::Grants,
    config_key: hd_base::Hash128,
    denied_message: Option<String>,
    c: &[crate::node::CLibrary],
) -> Result<Vec<u8>, String> {
    let image = hd_run::artifact::parse_bytes(native_bytes)?;
    let imports = hd_run::module_imports(image.startup)?;
    let name = host::standalone::runtime_name(&imports, !c.is_empty());
    let stub_path = runtime_stub(name)?;
    // Only `HD_RUNTIME` can name the other one: say so now, not when it runs.
    if name == host::standalone::RUNTIME
        && stub_path
            .file_stem()
            .is_some_and(|stem| stem.to_string_lossy().ends_with("-offline"))
    {
        return Err(format!(
            "the program uses `Http`, `HttpServer`, `Net` or a C library, and the runtime {} has none of them; \
             set HD_RUNTIME to {name}, or unset it",
            stub_path.display()
        ));
    }
    let stub_key = standalone_key()?;
    let stub_bytes =
        std::fs::read(&stub_path).map_err(|e| format!("{}: {e}", stub_path.display()))?;
    let frames_path = crate::selfhost::frames_image()?;
    let frames_bytes =
        std::fs::read(&frames_path).map_err(|e| format!("{}: {e}", frames_path.display()))?;
    let serving_bytes = serving_image(&imports)?;
    let images = host::standalone::Images {
        native: native_bytes,
        frames: &frames_bytes,
        serving: &serving_bytes,
    };
    let config = host::standalone::StandaloneConfig {
        program,
        grants,
        wall_ms: None,
        config_key,
        stub_key,
        denied_message,
        c_libraries: libraries(c),
    };
    let stub_cache = crate::cache_root().join("native");
    host::standalone::package_cached(&stub_bytes, &images, &config, Some(&stub_cache))
}

/// The first word of an `hd` that only runs a pack of [`Packs`], which is the next.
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

/// A folder of programs that `hd` starts as processes of their own
/// (`host::standalone::pack`), until this is dropped.
pub(crate) struct Packs {
    dir: std::path::PathBuf,
    count: usize,
}

/// A program of [`Packs`], which hd linked, with its grants and C providers.
pub(crate) struct Pack<'a> {
    pub(crate) name: String,
    /// Names it among the builds that take machine code from each other.
    pub(crate) artifact: &'a std::path::Path,
    pub(crate) module: crate::asked::build::Module,
    pub(crate) grants: hd_run::Grants,
    pub(crate) c: &'a [crate::node::CLibrary],
}

impl Packs {
    pub(crate) fn new() -> Result<Packs, String> {
        let since = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("hd-packs-{}-{since}", std::process::id()));
        let mut make = std::fs::DirBuilder::new();
        // They are code, so no other user may have made the folder or write to it.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
        make.create(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Packs { dir, count: 0 })
    }

    /// Adds `pack`: what starts it, and the words before its own.
    pub(crate) fn add(&mut self, pack: Pack<'_>) -> Result<(String, Vec<String>), String> {
        let native = crate::asked::build::image_bytes(pack.module, pack.artifact, false)?;
        let frames = crate::selfhost::frames_image()?;
        let frames = std::fs::read(&frames).map_err(|e| format!("{}: {e}", frames.display()))?;
        let images = host::standalone::Images {
            native: &native,
            frames: &frames,
            serving: &[],
        };
        let config = host::standalone::StandaloneConfig {
            program: pack.name,
            grants: pack.grants,
            wall_ms: None,
            config_key: hd_base::Hash128(0),
            stub_key: hd_base::Hash128(0),
            denied_message: None,
            c_libraries: libraries(pack.c),
        };
        let path = self.dir.join(self.count.to_string());
        self.count += 1;
        std::fs::write(&path, host::standalone::pack(&images, &config)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let hd = std::env::current_exe().map_err(|e| format!("the path of hd: {e}"))?;
        let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
        Ok((text(&hd), vec![RUN_PACK.to_owned(), text(&path)]))
    }
}

impl Drop for Packs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The image that serves the system calls of an executable with these imports, or
/// nothing if it needs none.
fn serving_image(imports: &[(String, String)]) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    if host::Network::is_served(imports) {
        let path = super::served::image()?;
        return std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()));
    }
    let _ = imports;
    Ok(Vec::new())
}

/// A build's release image (#2826): each function that the last build of
/// `out` compiled too takes that build's machine code from the code cache, so
/// an edit recompiles only the functions it changed. `linked` says that hd
/// linked the module itself.
pub(crate) fn precompile_reusing(
    wasm: &[u8],
    out: &std::path::Path,
    epochs: bool,
    linked: bool,
) -> Result<Vec<u8>, String> {
    let _code = code_cache();
    let artifact = out.as_os_str().as_encoded_bytes();
    host::precompile_reusing(wasm, crate::default_jobs(), artifact, epochs, linked)
}

/// The stack a test worker thread needs to host a guest.
pub(crate) fn worker_stack() -> usize {
    host::thread_stack(&host::EngineConfig::default())
}

/// A session, and the code cache its inputs share with earlier runs, which goes
/// after it.
struct Live {
    session: host::NativeSession,
    _code: Option<host::CodeCache>,
}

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
    // Before the engine, so its inputs reuse earlier runs' functions.
    let code = code_cache();
    let engine = host::NativeEngine::new(host::EngineConfig {
        linked: true,
        ..host::EngineConfig::default()
    })?;
    let session = engine.session(&setup, host::HostIo::process(), records);
    let session = session.map_err(|error| match error {
        hd_run::StartError::Refused(message) | hd_run::StartError::Engine(message) => message,
    })?;
    Ok(Box::new(Live {
        session,
        _code: code,
    }))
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
        std::sync::Arc::new(self.session.stopper())
    }

    fn run(
        &mut self,
        module: hd_run::artifact::Image<'_>,
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<host::Ran, String> {
        match module {
            hd_run::artifact::Image::Wasm(wasm) | hd_run::artifact::Image::Linked(wasm) => {
                self.session.run(wasm, sources, live)
            }
            // SAFETY: the image is one that the program `hd` made in this process.
            hd_run::artifact::Image::Native(native) => unsafe {
                self.session.run_image(native, sources, live)
            },
        }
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

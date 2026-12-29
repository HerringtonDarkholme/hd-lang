//! Which engine runs a program: V8 through Node (`node::run`, the
//! developer default), or one in this process, Wasmtime (`hd_run_wasmtime`) or
//! hd's own, `native` (`hd_run_native`), chosen by `--engine NAME` or else
//! `HD_ENGINE`. Those in this process run the default profile's `Console`, `ConsoleInput`, `Clock`, `Args`, `Env`, `FsRead`,
//! `FsWrite`, `Process`, `Random`, `Sys`, `Http`, `Net` and their handle traits; a
//! package host trait selects Node before startup unless `--engine` names
//! an engine in this process, or every one has a C provider, which selects one. `test_run.rs`
//! runs the cases of `hd test`.
//!
//! The wasmtime engine is the `wasmtime` cargo feature, off by default.
//! The `dist` feature enables it for the optimized shipped compiler; developer
//! and test builds with debug assertions keep Node as their default.
//! `in_process.rs` and `wasmtime.rs` have it; a build without the feature
//! has `absent.rs` and `no_wasmtime.rs` in their place, and naming the engine is an error.
//! The feature `native` adds hd's own engine, on x86-64 Linux, where `build.rs`
//! sets `native_engine`.

use std::path::Path;

use hd_driver::{EngineTarget, OptLevel};
use hd_run::{HostSetup, Limits, RunEnd};

#[cfg_attr(not(feature = "wasmtime"), path = "engine/no_wasmtime.rs")]
mod wasmtime;

/// The engines in this process, each a module of the same items.
#[cfg(feature = "wasmtime")]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "engine"]
pub(crate) mod on_wasmtime {
    use hd_run_wasmtime as host;
    const NAME: &str = "wasmtime";
    #[path = "in_process.rs"]
    mod in_process;
    pub(crate) use in_process::*;
}
#[cfg(not(feature = "wasmtime"))]
use absent as on_wasmtime;
#[cfg(native_engine)]
#[allow(clippy::duplicate_mod, reason = "the same sources over two hosts")]
#[path = "engine"]
pub(crate) mod on_native {
    use hd_run_native as host;
    const NAME: &str = "native";
    #[path = "in_process.rs"]
    mod in_process;
    pub(crate) use in_process::*;
}
#[cfg(not(native_engine))]
use absent as on_native;
#[cfg(not(native_engine))]
mod absent;

/// A durable run's engine, as the host holds it
/// (`hd_run_wasmtime::Wrapped`).
pub(crate) type DurableEngine = std::sync::Arc<std::sync::Mutex<dyn hd_run::durable::Engine>>;

/// The explicit program limit, which has no default (`cli.limit.none`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgramLimits {
    pub wall_ms: Option<u64>,
}

impl From<ProgramLimits> for Limits {
    fn from(limits: ProgramLimits) -> Self {
        Self {
            fuel: None,
            wall_ms: limits.wall_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineKind {
    Node,
    Wasmtime,
    /// hd's own engine, whose machine code QBE makes.
    Native,
}

impl Default for EngineKind {
    fn default() -> Self {
        if cfg!(all(feature = "dist", not(debug_assertions))) {
            Self::Wasmtime
        } else {
            Self::Node
        }
    }
}

impl EngineKind {
    /// The stack a test worker thread needs, when the engine asks for one.
    pub(crate) fn worker_stack(self, level: OptLevel) -> Option<usize> {
        match self {
            Self::Node => None,
            Self::Wasmtime => Some(on_wasmtime::worker_stack(level)),
            Self::Native => Some(on_native::worker_stack(level)),
        }
    }

    /// The target a build that this engine runs is tuned for
    /// (`docs/compiler/optimizer.md` (optimization pipelines) §5). hd's own
    /// engine takes the modules made for Wasmtime: both compile a whole
    /// function ahead of time, with the same Wasm features.
    pub(crate) const fn target(self) -> EngineTarget {
        match self {
            Self::Node => EngineTarget::V8,
            Self::Wasmtime | Self::Native => EngineTarget::Wasmtime,
        }
    }

    /// Its name, as `--engine` takes it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Wasmtime => "wasmtime",
            Self::Native => "native",
        }
    }

    /// The engines that this build has, its default first.
    fn all() -> Vec<EngineKind> {
        let mut all = vec![Self::Node];
        if NO_WASMTIME.is_none() {
            all.push(Self::Wasmtime);
        }
        if cfg!(native_engine) {
            all.push(Self::Native);
        }
        if Self::default() == Self::Wasmtime {
            all.swap(0, 1);
        }
        all
    }

    /// Their names.
    pub(crate) fn offered() -> String {
        let names: Vec<_> = Self::all().into_iter().map(Self::name).collect();
        names.join(" ")
    }

    /// The engine `name`, if this build has it.
    pub(crate) fn named(name: &str) -> Option<EngineKind> {
        Self::all().into_iter().find(|engine| engine.name() == name)
    }
}

/// Runs a built program to its end on `kind`, with the process's standard
/// streams, with the Wasm frames of the trap it ended in, innermost first
/// (empty when it ended any other way). `level` selects wasmtime's engine
/// options. On Node the program and its configuration are in the directory
/// `site`, which the run removes.
///
/// An unhandled Ctrl-C ends `hd` by the signal (`cli.cancel.kill`): on
/// wasmtime at once, the children's groups first (`hd_run::groups`); on
/// Node `hd` passes each signal on to the program's process
/// (`cli.cancel.forward`), which takes it by its own `Signals` wait or
/// ends by it, and then `hd` ends by it too.
pub(crate) fn run(
    kind: EngineKind,
    level: OptLevel,
    image: hd_run::artifact::Image<'_>,
    host: &HostSetup,
    site: Option<crate::node::Scratch>,
    c: &[crate::node::CLibrary],
    sampling: Option<&Path>,
    durable: Option<&DurableEngine>,
) -> Result<RunEnd, String> {
    match kind {
        EngineKind::Node => {
            if durable.is_some() {
                return Err(
                    "a durable run runs on wasmtime or native; add `--engine wasmtime`".into(),
                );
            }
            if sampling.is_some() {
                return Err("guest profiling requires `--engine wasmtime`".into());
            }
            let hd_run::artifact::Image::Wasm(_) = image else {
                return Err("a .cwasm module does not run on Node; build `--format wasm` for a portable module".into());
            };
            let site = site.ok_or("internal: the program has no directory to run in")?;
            Ok(crate::node::run(site, &host.args))
        }
        // Both bind the C providers `c` and refuse any other reachable package
        // trait before guest start.
        EngineKind::Wasmtime => on_wasmtime::run(level, image, host, c, sampling, durable),
        EngineKind::Native => on_native::run(level, image, host, c, sampling, durable),
    }
}

/// Stops the input that a session runs, or forgets a stop of none that ran.
#[cfg(feature = "wasmtime")]
pub(crate) trait Stopper: Send + Sync {
    fn stop(&self);
    fn clear(&self);
}

/// What one run of a session program did (`hd_run_wasmtime::Ran`): the
/// inputs it replayed, skipped (`cli.repl.rebuild.stopped`) and dropped
/// (`cli.repl.rebuild.prefix`), and how the new input ended, when it ran.
#[cfg(feature = "wasmtime")]
pub(crate) struct Ran {
    pub(crate) kept: Vec<u32>,
    pub(crate) skipped: Vec<u32>,
    pub(crate) dropped: Vec<u32>,
    pub(crate) reason: Option<String>,
    pub(crate) live: Option<(RunEnd, hd_run::journal::End)>,
}

/// A session of the REPL on an engine in this process
/// (`hd_run_wasmtime::WasmtimeSession`): it holds the record of its inputs,
/// and replays them.
#[cfg(feature = "wasmtime")]
pub(crate) trait Session {
    fn stopper(&self) -> std::sync::Arc<dyn Stopper>;

    /// Runs the session program `wasm`: replays the session's inputs from
    /// its journal, each of its text in `sources`, then runs input `live`
    /// when one is asked for.
    fn run(
        &mut self,
        wasm: &[u8],
        sources: &[(u32, &str)],
        live: Option<u32>,
    ) -> Result<Ran, String>;

    /// Forgets an empty rebuilt prefix without replacing its provider.
    fn clear(&mut self) -> Result<(), String>;

    /// Whether the journal still records, so the session can run another
    /// input.
    fn recording(&self) -> bool;

    fn take_journal_notice(&mut self) -> bool;
}

/// A session of a REPL on `kind` and this process's own streams, which the
/// program `hd` shares. None on Node, whose session is the program's
/// (`selfhost/src/command/node_session.hd`).
#[cfg(feature = "wasmtime")]
pub(crate) fn session(kind: EngineKind) -> Result<Option<Box<dyn Session>>, String> {
    match kind {
        EngineKind::Node => Ok(None),
        EngineKind::Wasmtime => on_wasmtime::session().map(Some),
        EngineKind::Native => on_native::session().map(Some),
    }
}

/// The key of a release image, with epoch checks when `epochs`
/// (`hd_run_wasmtime::EngineConfig::epochs`).
pub(crate) fn native_key(kind: EngineKind, epochs: bool) -> Result<hd_base::Hash128, String> {
    match kind {
        EngineKind::Node => Err(NO_IMAGE.into()),
        EngineKind::Wasmtime => on_wasmtime::native_key(epochs),
        EngineKind::Native => on_native::native_key(epochs),
    }
}

/// ruled out: `cli.native.engine`, which the program `hd` keeps.
const NO_IMAGE: &str = "internal: an image for Node";

/// Whether ported stages run in a Node process: this build has no
/// Wasmtime. Their images are then immutable hash-named copies of their
/// verified Wasm modules in the images folder.
pub(crate) const STAGES_ON_NODE: bool = NO_WASMTIME.is_some();

/// Why this build runs nothing on Wasmtime, if so.
pub(crate) const NO_WASMTIME: Option<&str> = wasmtime::UNAVAILABLE;

/// The runner of the ported stages' programs. On Node each verified module is
/// copied once to an immutable hash-named file in the images folder (where the
/// Node host's modules go too), so a concurrent `scripts/build-stages.sh`
/// never swaps a stage after verification. `unusable` hears why there is no
/// Node to run them on, or no image of one.
pub(crate) fn stage_runner(
    programs: &[hd_stages::Program],
    unusable: fn(&str),
) -> Result<std::sync::Arc<dyn hd_driver::selfhost::StageRunner>, String> {
    let images = programs
        .iter()
        .map(|&p| Ok((p, crate::selfhost::stage_image(p)?)))
        .collect::<Result<Vec<_>, String>>()?;
    #[cfg(not(feature = "wasmtime"))]
    {
        let mut files = Vec::with_capacity(images.len());
        for (program, image) in &images {
            files.push((*program, image.file()?));
        }
        let stages: Vec<_> = files.iter().map(|(p, file)| (*p, &**file)).collect();
        let host = crate::selfhost::keep(hd_stages::node::keep_host)?;
        Ok(std::sync::Arc::new(hd_stages::node::NodeStages::new(
            &stages,
            &host,
            crate::node::node_program(),
            unusable,
        )))
    }
    #[cfg(feature = "wasmtime")]
    Ok(wasmtime::stage_runner(images, unusable))
}

/// The key of what makes a stage's image from its Wasm.
#[cfg_attr(not(feature = "wasmtime"), allow(clippy::unnecessary_wraps))]
pub(crate) fn stage_image_key() -> Result<hd_base::Hash128, String> {
    #[cfg(not(feature = "wasmtime"))]
    return Ok(hd_base::hash128(b"stage-wasm-v1"));
    #[cfg(feature = "wasmtime")]
    wasmtime::stage_key(hd_base::work::on())
}

/// The image of a stage's module, of key `key`: under `HD_WORK`, one whose
/// code counts the instructions it runs. cost: one native compile,
/// or on Node one copy.
#[cfg_attr(not(feature = "wasmtime"), allow(clippy::unnecessary_wraps))]
pub(crate) fn stage_image(wasm: &[u8], key: hd_base::Hash128) -> Result<Vec<u8>, String> {
    #[cfg(not(feature = "wasmtime"))]
    {
        let _ = key;
        Ok(wasm.to_vec())
    }
    #[cfg(feature = "wasmtime")]
    wasmtime::precompile_stage(wasm, hd_base::work::on()).and_then(|native| {
        hd_run::artifact::encode(native, wasm, key, hd_run::artifact::Maker::Wasmtime)
    })
}

/// The image of the program `hd`, of key `key`, which the ordinary runner
/// maps ([`stage_image`] is a stage's).
#[cfg(feature = "wasmtime")]
pub(crate) fn program_image(wasm: &[u8], key: hd_base::Hash128) -> Result<Vec<u8>, String> {
    wasmtime::precompile_stage(wasm, false).and_then(|native| {
        hd_run::artifact::encode(native, wasm, key, hd_run::artifact::Maker::Wasmtime)
    })
}

/// The key of the native compiler that makes [`program_image`].
#[cfg(feature = "wasmtime")]
pub(crate) fn program_key() -> Result<hd_base::Hash128, String> {
    wasmtime::stage_key(false)
}

/// Whether `path`, which its key names, is the whole image of `key`. On Node a
/// module has no key inside: it is written elsewhere and renamed atomically,
/// so one that is there under its hash-named path is whole.
pub(crate) fn has_stage_image(path: &Path, key: hd_base::Hash128) -> bool {
    #[cfg(not(feature = "wasmtime"))]
    {
        let _ = key;
        path.is_file()
    }
    #[cfg(feature = "wasmtime")]
    hd_run::artifact::Native::open(path).is_ok_and(|image| image.key == key)
}

/// A release image for `kind`, with epoch checks when `epochs`, reusing the
/// machine code of the last build of `out`.
pub(crate) fn precompile_reusing(
    kind: EngineKind,
    wasm: &[u8],
    out: &Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    match kind {
        EngineKind::Node => Err(NO_IMAGE.into()),
        EngineKind::Wasmtime => on_wasmtime::precompile_reusing(wasm, out, epochs),
        EngineKind::Native => on_native::precompile_reusing(wasm, out, epochs),
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineKind, ProgramLimits};
    use hd_run::Limits;

    #[cfg(all(feature = "dist", not(debug_assertions)))]
    #[test]
    fn shipped_build_defaults_to_wasmtime() {
        assert_eq!(EngineKind::default(), EngineKind::Wasmtime);
        assert!(super::wasmtime::UNAVAILABLE.is_none());
    }

    #[cfg(not(all(feature = "dist", not(debug_assertions))))]
    #[test]
    fn developer_and_test_builds_default_to_node() {
        assert_eq!(EngineKind::default(), EngineKind::Node);
    }

    #[test]
    fn program_limits_preserve_omission_zero_and_explicit_values() {
        for wall_ms in [None, Some(0), Some(500)] {
            assert_eq!(
                Limits::from(ProgramLimits { wall_ms }),
                Limits {
                    fuel: None,
                    wall_ms,
                }
            );
        }
    }
}

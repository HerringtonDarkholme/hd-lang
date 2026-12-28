//! Which engine runs a program: V8 through Node (`node::run`, the
//! developer default) or wasmtime in-process (`hd_run_wasmtime`), chosen by
//! `--engine NAME` or else `HD_ENGINE`. wasmtime runs the default
//! profile's `Console`, `ConsoleInput`, `Clock`, `Args`, `Env`, `FsRead`,
//! `FsWrite`, `Process`, `Random`, `Sys`, `Http`, `Net` and their handle traits; a
//! package host trait selects Node before startup unless `--engine` names
//! Wasmtime, or every one has a C provider, which selects Wasmtime. `test_run.rs`
//! runs the cases of `hd test`.
//!
//! The wasmtime engine is the `wasmtime` cargo feature, off by default.
//! The `dist` feature enables it for the optimized shipped compiler; developer
//! and test builds with debug assertions keep Node as their default.
//! `wasmtime.rs` has it; a build without the feature compiles
//! `no_wasmtime.rs` in its place, and naming the engine is an error.

use std::path::Path;

use hd_driver::{EngineTarget, OptLevel};
use hd_run::{HostSetup, Limits, RunEnd};

#[cfg_attr(not(feature = "wasmtime"), path = "engine/no_wasmtime.rs")]
mod wasmtime;
#[cfg(feature = "wasmtime")]
pub(crate) use wasmtime::{code_cache, libraries, session, worker_stack};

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
            Self::Wasmtime => Some(wasmtime::worker_stack(level)),
        }
    }

    /// The target a build that this engine runs is tuned for
    /// (`docs/compiler/optimizer.md` (optimization pipelines) §5).
    pub(crate) const fn target(self) -> EngineTarget {
        match self {
            Self::Node => EngineTarget::V8,
            Self::Wasmtime => EngineTarget::Wasmtime,
        }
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
                return Err("a durable run runs on wasmtime; add `--engine wasmtime`".into());
            }
            if sampling.is_some() {
                return Err("guest profiling requires `--engine wasmtime`".into());
            }
            let hd_run::artifact::Image::Wasm(_) = image else {
                return Err("a .cwasm module requires wasmtime; build `--format wasm` for a portable module".into());
            };
            let site = site.ok_or("internal: the program has no directory to run in")?;
            Ok(crate::node::run(site, &host.args))
        }
        EngineKind::Wasmtime => {
            // The native engine binds the C providers `c` and refuses any
            // other reachable package trait before guest start.
            wasmtime::run(level, image, host, c, sampling, durable)
        }
    }
}

/// The key of a release image, with epoch checks when `epochs`
/// (`hd_run_wasmtime::EngineConfig::epochs`).
pub(crate) fn native_key(epochs: bool) -> Result<hd_base::Hash128, String> {
    wasmtime::native_key(epochs)
}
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
    wasmtime::precompile_stage(wasm, hd_base::work::on())
        .and_then(|native| hd_run::artifact::encode(native, wasm, key))
}

/// The image of the program `hd`, of key `key`, which the ordinary runner
/// maps ([`stage_image`] is a stage's).
#[cfg(feature = "wasmtime")]
pub(crate) fn program_image(wasm: &[u8], key: hd_base::Hash128) -> Result<Vec<u8>, String> {
    wasmtime::precompile_stage(wasm, false)
        .and_then(|native| hd_run::artifact::encode(native, wasm, key))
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

/// A release image, with epoch checks when `epochs`, reusing the machine
/// code of the last build of `out`.
pub(crate) fn precompile_reusing(
    wasm: &[u8],
    out: &std::path::Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    wasmtime::precompile_reusing(wasm, out, epochs)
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

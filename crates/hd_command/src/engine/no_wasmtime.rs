//! The wasmtime engine's place in a build without the `wasmtime` feature.
//! `--engine wasmtime` and `HD_ENGINE=wasmtime` are refused when the engine
//! name is read (`UNAVAILABLE`), so nothing below runs. Each item still
//! says the same thing, in case a caller gets past the check.

use hd_run::{HostSetup, RunEnd};

const MISSING: &str = "this build of hd has no wasmtime engine; rebuild with `--features wasmtime`";

/// Why this build lacks the engine.
pub(crate) const UNAVAILABLE: Option<&str> = Some(MISSING);

fn missing<T>() -> Result<T, String> {
    Err(MISSING.to_owned())
}

pub(crate) fn run(
    _level: hd_driver::OptLevel,
    _image: hd_run::artifact::Image<'_>,
    _host: &HostSetup,
    _c: &[crate::node::CLibrary],
    _sampling: Option<&std::path::Path>,
    _durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    missing()
}

/// No guest runs, so a worker thread keeps the default stack.
pub(crate) fn worker_stack(_level: hd_driver::OptLevel) -> usize {
    0
}

pub(crate) fn native_key(_epochs: bool) -> Result<hd_base::Hash128, String> {
    missing()
}
pub(crate) fn precompile_stage(_wasm: &[u8], _metered: bool) -> Result<Vec<u8>, String> {
    missing()
}
pub(crate) fn stage_key(_metered: bool) -> Result<hd_base::Hash128, String> {
    missing()
}
pub(crate) fn precompile_reusing(
    _wasm: &[u8],
    _out: &std::path::Path,
    _epochs: bool,
) -> Result<Vec<u8>, String> {
    missing()
}

pub(crate) fn stage_runner(
    _images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    _unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    unreachable!("ruled out: without Wasmtime the stages run on Node")
}

//! The place of an engine in this process that this build lacks. `--engine NAME`
//! and `HD_ENGINE=NAME` are refused when the name is read, so nothing below
//! runs. Each item still says the same thing, in case a caller gets past the
//! check.

use hd_run::{HostSetup, RunEnd};

fn missing<T>() -> Result<T, String> {
    Err("this build of hd lacks that engine".to_owned())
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
pub(crate) fn precompile_reusing(
    _wasm: &[u8],
    _out: &std::path::Path,
    _epochs: bool,
) -> Result<Vec<u8>, String> {
    missing()
}

#[cfg(feature = "wasmtime")]
pub(crate) fn session() -> Result<Box<dyn super::Session>, String> {
    missing()
}

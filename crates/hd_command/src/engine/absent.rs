//! The place of the engine in this process in a build that lacks it. `--engine NAME`
//! and `HD_ENGINE=NAME` are refused when the name is read, so nothing below
//! runs. Each item still says the same thing, in case a caller gets past the
//! check.

use hd_run::{HostSetup, RunEnd};

fn missing<T>() -> Result<T, String> {
    Err("this build of hd lacks that engine".to_owned())
}

pub(crate) fn run(
    _module: &crate::asked::build::Module,
    _host: &HostSetup,
    _c: &[crate::node::CLibrary],
    _sampling: Option<&std::path::Path>,
    _durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    missing()
}

/// No guest runs, so a worker thread keeps the default stack.
pub(crate) fn worker_stack() -> usize {
    0
}

pub(crate) fn native_key(_epochs: bool) -> Result<hd_base::Hash128, String> {
    missing()
}
pub(crate) fn standalone_key() -> Result<hd_base::Hash128, String> {
    missing()
}
pub(crate) fn open_standalone(_path: &std::path::Path) -> Result<hd_run::artifact::Native, String> {
    missing()
}
pub(crate) fn open_standalone_keys(
    _path: &std::path::Path,
) -> Result<(hd_run::artifact::Native, hd_base::Hash128, hd_base::Hash128), String> {
    missing()
}
pub(crate) fn package_standalone(
    _native_bytes: &[u8],
    _program: String,
    _grants: hd_run::Grants,
    _config_key: hd_base::Hash128,
    _denied_message: Option<String>,
    _c: &[crate::node::CLibrary],
) -> Result<Vec<u8>, String> {
    missing()
}
pub(crate) fn precompile_reusing(
    _wasm: &[u8],
    _out: &std::path::Path,
    _epochs: bool,
    _linked: bool,
) -> Result<Vec<u8>, String> {
    missing()
}

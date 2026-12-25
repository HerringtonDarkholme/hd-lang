//! The wasmtime engine's place in a build without the `wasmtime` feature.
//! `--engine wasmtime` and `HD_ENGINE=wasmtime` are refused when the engine
//! name is read (`UNAVAILABLE`), so nothing below runs. Each item still
//! says the same thing, in case a caller gets past the check.

use hd_run::{HostSetup, RunEnd};

use super::{CaseRun, HostCase, ProgramLimits, TestEnv, TestPrograms};

const MISSING: &str = "this build of hd has no wasmtime engine; rebuild with `--features wasmtime`";

/// Why this build lacks the engine.
pub(crate) const UNAVAILABLE: Option<&str> = Some(MISSING);

fn missing<T>() -> Result<T, String> {
    Err(MISSING.to_owned())
}

/// No test module is ever prepared, so none can be held.
pub(crate) enum Prepared {}

/// No child programs are ever held.
pub(crate) enum Programs {}

impl Programs {
    pub(crate) fn new(
        _list: Vec<super::TestProgram>,
        _cwd: &std::path::Path,
    ) -> Result<Self, String> {
        missing()
    }
}

/// No session is ever started.
pub(crate) enum Session {}

impl Session {
    pub(crate) fn new(
        _level: hd_driver::OptLevel,
        _jobs: usize,
        _programs: Option<&TestPrograms>,
        _property: Option<&[u8]>,
    ) -> Result<Self, String> {
        missing()
    }

    pub(crate) fn prepare(
        &self,
        _wasm: &[u8],
        _integration: bool,
        _program: hd_base::Hash128,
    ) -> Result<Prepared, String> {
        match *self {}
    }

    pub(crate) fn run(
        &self,
        _prepared: &Prepared,
        _env: &TestEnv<'_>,
        _cases: &[HostCase],
        _next: &dyn Fn() -> Option<usize>,
        _limits: ProgramLimits,
        _done: &mut dyn FnMut(CaseRun),
    ) -> Result<(), String> {
        match *self {}
    }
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

pub(crate) fn tool_in_memory(
    _program: hd_stages::Program,
    _module: &[u8],
) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
    missing()
}
pub(crate) fn native_key(_epochs: bool) -> Result<hd_base::Hash128, String> {
    missing()
}
pub(crate) fn precompile(_wasm: &[u8]) -> Result<Vec<u8>, String> {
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
    _stages: &[(hd_stages::Program, &std::path::Path)],
) -> Result<std::sync::Arc<dyn hd_driver::selfhost::StageRunner>, String> {
    missing()
}

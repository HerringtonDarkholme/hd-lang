//! The syntax stage in a test process, for `hd_syntax::parse` and for the
//! driver (`hd_driver::selfhost`): one Node process, `node` on PATH, which
//! the first text starts.
//!
//! cost: one start of Node in a test process that parses; per text one
//! instance of the stage, about 0.5 ms, whose memory goes with it.

use std::ffi::OsStr;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::Parse;

use crate::node::{NodeStages, publish};
use crate::{Front, Program, StageRunner as _};

/// The runner of the embedded stage, and the stage's key.
///
/// # Panics
/// The build holds no stage (`scripts/build-stages.sh`), or its file cannot
/// be written.
#[must_use]
pub fn embedded() -> &'static (Arc<NodeStages>, Hash128) {
    static STAGE: OnceLock<(Arc<NodeStages>, Hash128)> = OnceLock::new();
    STAGE.get_or_init(|| start().unwrap_or_else(|why| panic!("{why}")))
}

fn start() -> Result<(Arc<NodeStages>, Hash128), String> {
    runner(Program::Syntax, crate::SYNTAX?)
}

fn runner(program: Program, wasm: &[u8]) -> Result<(Arc<NodeStages>, Hash128), String> {
    let key = hd_base::hash128(wasm);
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let module = dir.join(format!("{}-{:032x}.wasm", program.name(), key.0));
    if !module.is_file() {
        publish(&module, wasm)?;
    }
    let modules = [(program, module.as_path())];
    let stages = NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ());
    Ok((Arc::new(stages), key))
}

/// Starts the embedded package stage, whose first job is `settings`.
///
/// # Errors
/// As [`embedded`] panics, and as the stage's start.
pub fn packages(settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
    static STAGE: OnceLock<Result<Arc<NodeStages>, String>> = OnceLock::new();
    let stage = STAGE.get_or_init(|| Ok(runner(Program::Packages, crate::PACKAGES?)?.0));
    stage.as_ref().map_err(Clone::clone)?.packages(settings)
}

/// Gives `hd_syntax::parse` the embedded stage, in a test whose subject
/// parses.
pub fn install_parser() {
    hd_syntax::install_parser(|text| {
        let syntax = embedded().0.syntax(&Arc::from(text))?;
        let syntax = syntax.ok_or("the syntax stage declined the text")?;
        Ok(syntax.into_parse(text.as_bytes()))
    });
}

/// `hd_syntax::parse`, with the parser installed.
#[must_use]
pub fn parse(source: &[u8]) -> Parse {
    install_parser();
    hd_syntax::parse(source)
}

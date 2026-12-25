//! The embedded stages in a test process, each in a Node process, `node` on
//! PATH, which its first job starts: the syntax stage, for
//! `hd_syntax::parse` and for the driver (`hd_driver::selfhost`), the host
//! bindings' generators, and the ABI model's program.
//!
//! cost: one start of Node in a test process that parses; per text one
//! instance of the stage, about 0.5 ms, whose memory goes with it.

use std::ffi::OsStr;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::Parse;

use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::{NodeStages, publish};
use crate::{Program, Stage, StageRunner as _};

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
    let (stages, key) = runner(Program::Syntax, crate::SYNTAX)?;
    Ok((Arc::new(stages), key))
}

/// A runner of the embedded `module` of `program`, and the module's key.
fn runner(program: Program, module: Stage) -> Result<(NodeStages, Hash128), String> {
    let wasm = module?;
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
    Ok((stages, key))
}

/// The embedded generators of the host bindings, on a Node process of
/// their own.
///
/// # Panics
/// As [`embedded`].
#[must_use]
pub fn host_abi() -> HostAbi {
    static STAGE: OnceLock<NodeStages> = OnceLock::new();
    let stages = STAGE.get_or_init(|| start_on(Program::HostAbi, crate::HOST_ABI));
    HostAbi::new(stages.host_abi().unwrap_or_else(|why| panic!("{why}")))
}

fn start_on(program: Program, module: Stage) -> NodeStages {
    runner(program, module).map_or_else(|why| panic!("{why}"), |(stages, _)| stages)
}

/// The files that the ABI model's program writes for `sources`, each a path
/// and its text (`selfhost/src/bin/abi_model_stage.hd`).
///
/// # Errors
/// The host call table does not fit the sources.
///
/// # Panics
/// As [`embedded`], or the program gives something else.
pub fn abi_model(sources: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut job = Vec::new();
    number(&mut job, sources.len());
    for (path, text) in sources {
        block(&mut job, path.as_bytes());
        block(&mut job, text.as_bytes());
    }
    let stages = start_on(Program::AbiModel, crate::ABI_MODEL);
    let answered = answer(&mut *stages.jobs(Program::AbiModel)?, job)?;
    let mut rest = &answered[..];
    let count = length(&mut rest);
    let mut text = || {
        let bytes = length(&mut rest);
        let (text, after) = rest.split_at(bytes);
        rest = after;
        String::from_utf8(text.to_vec()).expect("the program writes UTF-8")
    };
    Ok((0..count).map(|_| (text(), text())).collect())
}

/// The next length of the program's answer: seven bits a byte, low first.
fn length(rest: &mut &[u8]) -> usize {
    let (mut value, mut shift) = (0, 0);
    loop {
        let (&byte, after) = rest.split_first().expect("a whole length");
        *rest = after;
        value |= usize::from(byte & 0x7f) << shift;
        shift += 7;
        if byte < 0x80 {
            return value;
        }
    }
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

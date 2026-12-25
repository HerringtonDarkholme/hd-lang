//! The embedded stages in a test process, for `hd_syntax::parse` and for the
//! driver (`hd_driver::selfhost`): Node processes, `node` on PATH, which
//! the first text or link starts.
//!
//! cost: one start of Node in a test process that parses or links, and one
//! compile of each stage in it; per text one instance of the syntax stage,
//! about 0.5 ms, whose memory goes with it, and per link one of the emitter
//! and one of the linker.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::Parse;

use crate::node::{NodeStages, publish};
use crate::{Program, Stage, StageRunner as _};

/// The runner of the embedded stages, and each stage's key.
pub struct Embedded {
    pub runner: Arc<NodeStages>,
    pub syntax: Hash128,
    pub emit: Hash128,
    pub link: Hash128,
}

/// # Panics
/// The build holds no stage (`scripts/build-stages.sh`), or its file cannot
/// be written.
#[must_use]
pub fn embedded() -> &'static Embedded {
    static STAGES: OnceLock<Embedded> = OnceLock::new();
    STAGES.get_or_init(|| start().unwrap_or_else(|why| panic!("{why}")))
}

fn start() -> Result<Embedded, String> {
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = |program: Program, stage: Stage| -> Result<(Hash128, PathBuf), String> {
        let wasm = stage?;
        let key = hd_base::hash128(wasm);
        let module = dir.join(format!("{}-{:032x}.wasm", program.name(), key.0));
        if !module.is_file() {
            publish(&module, wasm)?;
        }
        Ok((key, module))
    };
    let (syntax, parser) = file(Program::Syntax, crate::SYNTAX)?;
    let (emit, emitter) = file(Program::Emit, crate::EMIT)?;
    let (link, linker) = file(Program::Link, crate::LINK)?;
    let modules = [
        (Program::Syntax, parser.as_path()),
        (Program::Emit, emitter.as_path()),
        (Program::Link, linker.as_path()),
    ];
    let runner = Arc::new(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()));
    Ok(Embedded {
        runner,
        syntax,
        emit,
        link,
    })
}

/// Gives `hd_syntax::parse` the embedded stage, in a test whose subject
/// parses.
pub fn install_parser() {
    hd_syntax::install_parser(|text| {
        let syntax = embedded().runner.syntax(&Arc::from(text))?;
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

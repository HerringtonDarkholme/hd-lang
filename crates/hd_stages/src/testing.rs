//! The embedded stages in a test process, for `hd_syntax::parse` and for the
//! driver (`hd_driver::selfhost`): Node processes, `node` on PATH, which
//! the first text or link starts.
//!
//! cost: one start of Node in a test process that parses or links, and one
//! compile of each stage in it; per text one instance of the syntax stage,
//! about 0.5 ms, whose memory goes with it, and per link two of the code
//! stage.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::Parse;

use crate::node::{NodeStages, publish};
use crate::{Given, Program, Stage, StageRunner as _};

/// The runner of the embedded stages, and each stage's key.
pub struct Embedded {
    pub runner: Arc<NodeStages>,
    pub syntax: Hash128,
    pub code: Hash128,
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
    let (syntax, parser, _) = written(Program::Syntax, crate::SYNTAX)?;
    let (code, coder, dir) = written(Program::Code, crate::CODE)?;
    let modules = [
        (Program::Syntax, parser.as_path()),
        (Program::Code, coder.as_path()),
    ];
    let runner = Arc::new(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()));
    Ok(Embedded {
        runner,
        syntax,
        code,
    })
}

/// The documentation stage's answer to `job`, from an instance of its own.
///
/// # Errors
/// The build holds no such stage, or it failed.
pub fn documentation(job: Vec<u8>) -> Result<Vec<u8>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stages = STAGE
        .get_or_init(|| {
            let (_, module, dir) = written(Program::Doc, crate::DOC)?;
            let modules = [(Program::Doc, module.as_path())];
            Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let none = Given::Unit(Box::default());
    match stages
        .tool(Program::Doc)?
        .run(job, none, &mut |_| Vec::new())?
    {
        Given::Unit(columns) => columns[0]
            .clone()
            .ok_or("the stage gave no answer".to_owned()),
        Given::Syntax(_) => unreachable!("ruled out: the job began with a unit's columns"),
    }
}

/// The documentation's answer to `job` as a page gives it
/// (`stageAnswer` of `compiler-host.ts`), for the web compiler's native
/// tests. The stage is `doc`, which answers all that `page_doc` does.
#[must_use]
pub fn page_documentation(_page_doc: &[u8], job: &[u8]) -> Vec<u8> {
    match documentation(job.to_vec()) {
        Ok(bytes) => {
            let len = u32::try_from(bytes.len()).expect("a page's memory holds it");
            let head = [1, 1, len].map(u32::to_le_bytes);
            [&[0], head.as_flattened(), &bytes].concat()
        }
        Err(why) => [&[1], why.as_bytes()].concat(),
    }
}

/// Writes the module of `program` where every test process finds it, and
/// gives its key, its file and its folder.
fn written(program: Program, stage: Stage) -> Result<(Hash128, PathBuf, PathBuf), String> {
    let wasm = stage?;
    let key = hd_base::hash128(wasm);
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let module = dir.join(format!("{}-{:032x}.wasm", program.name(), key.0));
    if !module.is_file() {
        publish(&module, wasm)?;
    }
    Ok((key, module, dir))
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

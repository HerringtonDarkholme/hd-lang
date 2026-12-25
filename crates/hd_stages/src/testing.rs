//! The stages every `hd` runs ([`crate::ALONE`]), in a test process, for
//! `hd_syntax::parse` and for the driver (`hd_driver::selfhost`): Node
//! processes, `node` on PATH, which the first job starts.
//!
//! cost: one start of Node in a test process that parses, and one per
//! thread that optimizes at once; per text one instance of the syntax
//! stage, about 0.5 ms, whose memory goes with it.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::columns::Syntax;
use hd_syntax::{Lexed, Lexer, Parse};

use crate::node::{NodeStages, publish};
use crate::{Given, Program, StageRunner as _, Texts};

/// The runner of the embedded stages, and the key of each of
/// [`crate::ALONE`], in its order.
///
/// # Panics
/// A stage's file cannot be written.
#[must_use]
pub fn embedded() -> &'static (Arc<NodeStages>, Vec<Hash128>) {
    static STAGES: OnceLock<(Arc<NodeStages>, Vec<Hash128>)> = OnceLock::new();
    STAGES.get_or_init(|| start().unwrap_or_else(|why| panic!("{why}")))
}

fn start() -> Result<(Arc<NodeStages>, Vec<Hash128>), String> {
    let mut dir = PathBuf::new();
    let (mut files, mut keys) = (Vec::new(), Vec::new());
    for &(program, wasm) in crate::ALONE.iter().chain(&[(Program::Lex, crate::LEX)]) {
        keys.push(hd_base::hash128(wasm));
        let (module, beside) = written(program.name(), wasm)?;
        files.push((program, module));
        dir = beside;
    }
    keys.truncate(crate::ALONE.len());
    let modules: Vec<_> = files.iter().map(|(p, m)| (*p, m.as_path())).collect();
    let stages = NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ());
    Ok((Arc::new(stages), keys))
}

/// The documentation stage's answer to `job`, from an instance of its own.
///
/// # Errors
/// The stage's file cannot be written, or it failed.
pub fn documentation(job: Vec<u8>) -> Result<Vec<u8>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stages = STAGE
        .get_or_init(|| {
            let (module, dir) = written("doc", crate::DOC)?;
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

/// Writes the module of `name` where every test process finds it, and
/// gives its folder too.
fn written(name: &str, wasm: &[u8]) -> Result<(PathBuf, PathBuf), String> {
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let module = dir.join(format!("{name}-{:032x}.wasm", hd_base::hash128(wasm).0));
    if !module.is_file() {
        publish(&module, wasm)?;
    }
    Ok((module, dir))
}

static TEXTS: Texts = Texts::new(|| embedded().0.tool(Program::Lex));

/// Gives `hd_syntax::parse`, `lex` and `highlight` the embedded stages, in
/// a test whose subject calls them.
pub fn install_parser() {
    hd_syntax::install_lexer(Lexer {
        lex: |text| TEXTS.lex(text),
        highlight: |line| TEXTS.highlight(line),
    });
    hd_syntax::install_parser(|text| {
        let syntax = embedded().0.syntax(&Arc::from(text))?;
        let syntax = syntax.ok_or("the syntax stage declined the text")?;
        Ok(syntax.into_parse())
    });
}

/// What the embedded syntax stage gives of `text`.
///
/// # Panics
/// The stage fails or declines it.
#[must_use]
pub fn syntax(text: &str) -> Syntax {
    let given = embedded().0.syntax(&Arc::from(text));
    given.expect("the syntax stage").expect("its columns")
}

/// `hd_syntax::parse`, with the parser installed.
#[must_use]
pub fn parse(source: &[u8]) -> Parse {
    install_parser();
    hd_syntax::parse(source)
}

/// `hd_syntax::lex`, with the lexer installed.
#[must_use]
pub fn lex(source: &[u8]) -> Lexed {
    install_parser();
    hd_syntax::lex(source)
}

//! The embedded stages in a test process, each in a Node process, `node` on
//! PATH, which its first job starts: the syntax stage, for
//! `hd_syntax::parse`, the front stage, for the driver
//! (`hd_driver::selfhost`), the host
//! bindings' generators, and the ABI model's program.
//!
//! cost: one start of Node in a test process that parses; per text one
//! instance of the stage, about 0.5 ms, whose memory goes with it.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::columns::Syntax;
use hd_syntax::{Lexed, Lexer, Parse};

use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::{NodeStages, publish};
use crate::{Front, Given, Program, StageRunner as _, Texts};

/// The runner of the embedded front stage, and the stage's key.
///
/// # Panics
/// The stage's file cannot be written.
#[must_use]
pub fn front() -> &'static (Arc<NodeStages>, Hash128) {
    static STAGE: OnceLock<(Arc<NodeStages>, Hash128)> = OnceLock::new();
    STAGE.get_or_init(|| {
        let front = runner(Program::Front, crate::FRONT);
        front.map_or_else(
            |why| panic!("{why}"),
            |(stages, key)| (Arc::new(stages), key),
        )
    })
}

/// The runner of the embedded parser and of the lexer of short texts.
fn texts() -> &'static NodeStages {
    static STAGE: OnceLock<NodeStages> = OnceLock::new();
    STAGE.get_or_init(|| start_texts().unwrap_or_else(|why| panic!("{why}")))
}

fn start_texts() -> Result<NodeStages, String> {
    let (module, dir) = written("syntax", crate::SYNTAX)?;
    let (lexer, _) = written("lex", crate::LEX)?;
    let modules = [
        (Program::Syntax, module.as_path()),
        (Program::Lex, lexer.as_path()),
    ];
    let node = OsStr::new("node");
    Ok(NodeStages::new(&modules, &dir, node, |_| ()))
}

/// A runner of the embedded `module` of `program`, and the module's key.
fn runner(program: Program, module: &[u8]) -> Result<(NodeStages, Hash128), String> {
    let key = hd_base::hash128(module);
    let (module, dir) = written(program.name(), module)?;
    let modules = [(program, module.as_path())];
    let stages = NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ());
    Ok((stages, key))
}

/// Starts the embedded package stage.
///
/// # Errors
/// As [`embedded`] panics, and as the stage's start.
pub fn packages() -> Result<Box<dyn Front>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stage = STAGE.get_or_init(|| Ok(runner(Program::Packages, crate::PACKAGES)?.0));
    stage
        .as_ref()
        .map_err(Clone::clone)?
        .tool(Program::Packages)
}

/// The embedded generators of the host bindings, on a Node process of
/// their own.
///
/// # Panics
/// As [`front`].
#[must_use]
pub fn host_abi() -> HostAbi {
    static STAGE: OnceLock<NodeStages> = OnceLock::new();
    let stages = STAGE.get_or_init(|| start_on(Program::HostAbi, crate::HOST_ABI));
    HostAbi::new(
        stages
            .tool(Program::HostAbi)
            .unwrap_or_else(|why| panic!("{why}")),
    )
}

fn start_on(program: Program, module: &[u8]) -> NodeStages {
    runner(program, module).map_or_else(|why| panic!("{why}"), |(stages, _)| stages)
}

/// The files that the ABI model's program writes for `sources`, each a path
/// and its text (`selfhost/src/bin/abi_model_stage.hd`).
///
/// # Errors
/// The host call table does not fit the sources.
///
/// # Panics
/// As [`front`], or the program gives something else.
pub fn abi_model(sources: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut job = Vec::new();
    number(&mut job, sources.len());
    for (path, text) in sources {
        block(&mut job, path.as_bytes());
        block(&mut job, text.as_bytes());
    }
    let stages = start_on(Program::AbiModel, crate::ABI_MODEL);
    let answered = answer(&mut *stages.tool(Program::AbiModel)?, job)?;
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

/// The documentation stage's answer to `job`, from an instance of its own.
///
/// # Errors
/// The build holds no such stage, or it failed.
pub fn documentation(job: Vec<u8>) -> Result<Vec<u8>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stages = STAGE
        .get_or_init(|| Ok(runner(Program::Doc, crate::DOC)?.0))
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

static TEXTS: Texts = Texts::new(|| texts().tool(Program::Lex));

/// Gives `hd_syntax::parse`, `lex` and `highlight` the embedded stages, in
/// a test whose subject calls them.
pub fn install_parser() {
    hd_syntax::install_lexer(Lexer {
        lex: |text| TEXTS.lex(text),
        highlight: |line| TEXTS.highlight(line),
    });
    hd_syntax::install_parser(|text| {
        let syntax = texts().syntax(text)?;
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
    let given = texts().syntax(text);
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

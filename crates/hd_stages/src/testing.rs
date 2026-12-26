//! The embedded stages in a test process, each in a Node process, `node` on
//! PATH, which its first job starts: the syntax stage, for
//! `hd_syntax::parse`, the front, optimizer and code stages, for the driver
//! (`hd_driver::selfhost::embedded`, which runs them on Wasmtime when it is
//! built with it), the host bindings' generators, the ABI model's program,
//! the one that prints a body and the runners of the stage cases and of the
//! conformance suite.
//!
//! cost: one start of Node in a test process that parses or links, one per
//! thread that optimizes at once, and one
//! compile of each stage in it; per text one instance of the syntax stage,
//! about 0.5 ms, whose memory goes with it, and per link two of the code
//! stage.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::columns::Syntax;
use hd_syntax::{Lexed, Parse};

use crate::examples::{self, DocTest, Documentation, IncludeError, Source, Wants};
use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::{NodeStages, publish};
use crate::{Front, Given, Program, StageRunner, Texts};

/// The runner of the driver's embedded stages, and each one's key.
pub struct Embedded {
    pub runner: Arc<dyn StageRunner>,
    pub front: Hash128,
    pub opt: Hash128,
    pub code: Hash128,
}

impl Embedded {
    /// The stages on `runner`. A key is its module's on every engine, since
    /// the results are the same.
    ///
    /// cost: one hash of each module.
    #[must_use]
    pub fn on(runner: Arc<dyn StageRunner>) -> Embedded {
        Embedded {
            runner,
            front: hd_base::hash128(crate::FRONT),
            opt: hd_base::hash128(crate::OPT),
            code: hd_base::hash128(crate::CODE),
        }
    }
}

/// The stages that every build of the driver runs, on Node, and the `lex`
/// stage, which finds its modules.
///
/// # Panics
/// The stage's file cannot be written.
#[must_use]
pub fn embedded() -> &'static Embedded {
    static STAGES: OnceLock<Embedded> = OnceLock::new();
    STAGES.get_or_init(|| start().unwrap_or_else(|why| panic!("{why}")))
}

fn start() -> Result<Embedded, String> {
    let (resolver, _) = written(Program::Front, crate::FRONT)?;
    let (optimizer, _) = written(Program::Opt, crate::OPT)?;
    let (coder, _) = written(Program::Code, crate::CODE)?;
    let (lexer, dir) = written(Program::Lex, crate::LEX)?;
    let modules = [
        (Program::Front, resolver.as_path()),
        (Program::Opt, optimizer.as_path()),
        (Program::Code, coder.as_path()),
        (Program::Lex, lexer.as_path()),
    ];
    let runner = NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ());
    Ok(Embedded::on(Arc::new(runner)))
}

/// The runner of the embedded parser and of the lexer of short texts.
fn texts() -> &'static NodeStages {
    static STAGE: OnceLock<NodeStages> = OnceLock::new();
    STAGE.get_or_init(|| start_texts().unwrap_or_else(|why| panic!("{why}")))
}

fn start_texts() -> Result<NodeStages, String> {
    let (parser, _) = written(Program::Syntax, crate::SYNTAX)?;
    let (lexer, dir) = written(Program::Lex, crate::LEX)?;
    let modules = [
        (Program::Syntax, parser.as_path()),
        (Program::Lex, lexer.as_path()),
    ];
    Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
}

/// A runner of the embedded `module` of `program`.
fn runner(program: Program, module: &[u8]) -> Result<NodeStages, String> {
    let (module, dir) = written(program, module)?;
    let modules = [(program, module.as_path())];
    Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
}

/// Starts the embedded package stage.
///
/// # Errors
/// As [`embedded`] panics, and as the stage's start.
pub fn packages() -> Result<Box<dyn Front>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stage = STAGE.get_or_init(|| runner(Program::Packages, crate::PACKAGES));
    stage
        .as_ref()
        .map_err(Clone::clone)?
        .tool(Program::Packages)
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
    HostAbi::new(
        stages
            .tool(Program::HostAbi)
            .unwrap_or_else(|why| panic!("{why}")),
    )
}

fn start_on(program: Program, module: &[u8]) -> NodeStages {
    runner(program, module).unwrap_or_else(|why| panic!("{why}"))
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
    let answered = answer(&mut *stages.tool(Program::AbiModel)?, job, &mut |_| {
        Vec::new()
    })?;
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

/// The text of the body whose wire form is `body`
/// (`selfhost/src/bin/tir_view_stage.hd`). `fields` answers what the program
/// asks: the names and types of the fields that the text wants.
///
/// # Errors
/// The body or an answer does not read.
pub fn tir_view(body: Vec<u8>, fields: &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Result<String, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stages = STAGE
        .get_or_init(|| runner(Program::TirView, crate::TIR_VIEW))
        .as_ref()
        .map_err(Clone::clone)?;
    let text = answer(&mut *stages.tool(Program::TirView)?, body, fields)?;
    String::from_utf8(text).map_err(|e| e.to_string())
}

/// The runner of the stage cases (`selfhost/src/bin/cases_stage.hd`).
pub static CASES: Runner = Runner(Program::Cases, crate::CASES, OnceLock::new());

/// The runner of the conformance suite
/// (`selfhost/src/bin/conformance_stage.hd`).
pub static CONFORMANCE: Runner = Runner(Program::Conformance, crate::CONFORMANCE, OnceLock::new());

/// A program that runs a suite of tests, whose jobs and answers are JSON.
pub struct Runner(Program, &'static [u8], OnceLock<Result<NodeStages, String>>);

impl Runner {
    /// The program's answer to `job`, with `serve` for what it asks. Each job
    /// has an instance of its own, so jobs run beside each other, a Node
    /// process for each.
    ///
    /// # Errors
    /// The program failed.
    pub fn run(
        &self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let stages = (self.2.get_or_init(|| runner(self.0, self.1)))
            .as_ref()
            .map_err(Clone::clone)?;
        answer(&mut *stages.tool(self.0)?, job, serve)
    }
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

/// The answer to `job`, one of the page's editor's
/// (`selfhost/src/bin/edit_stage.hd`), from an instance of its own, with `serve`
/// for what it asks.
///
/// # Errors
/// The build holds no such stage, or it failed.
pub fn editor(
    job: Vec<u8>,
    serve: &mut (dyn FnMut(&[u8]) -> Vec<u8> + '_),
) -> Result<Vec<u8>, String> {
    static STAGE: OnceLock<Result<NodeStages, String>> = OnceLock::new();
    let stages = STAGE
        .get_or_init(|| runner(Program::Edit, crate::EDIT))
        .as_ref()
        .map_err(Clone::clone)?;
    let none = Given::Unit(Box::default());
    match stages.tool(Program::Edit)?.run(job, none, serve)? {
        Given::Unit(columns) => columns[0]
            .clone()
            .ok_or("the stage gave no answer".to_owned()),
        Given::Syntax(_) => unreachable!("ruled out: the job began with a unit's columns"),
    }
}

/// Writes the module of `program` where every test process finds it, and
/// gives its file and its folder.
fn written(program: Program, wasm: &[u8]) -> Result<(PathBuf, PathBuf), String> {
    let key = hd_base::hash128(wasm);
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let module = dir.join(format!("{}-{:032x}.wasm", program.name(), key.0));
    if !module.is_file() {
        publish(&module, wasm)?;
    }
    Ok((module, dir))
}

static TEXTS: Texts = Texts::new(|| texts().tool(Program::Lex));

/// Gives `hd_syntax::parse` and `lex` the embedded stages, in a test whose
/// subject calls them.
pub fn install_parser() {
    hd_syntax::install_lexer(hd_syntax::Lexer {
        lex: |text| TEXTS.lex(text),
        modules: |job, ask| TEXTS.modules(job, ask),
        names: |text| TEXTS.names(text),
    });
    hd_syntax::install_parser(|text| {
        let syntax = texts().syntax(text)?;
        let syntax = syntax.ok_or("the syntax stage declined the text")?;
        Ok(syntax.into_parse())
    });
}

/// The documentation of each of `files` ([`Texts::documentation`]).
///
/// # Panics
/// The stage fails.
pub fn documentation_of(
    root: &str,
    files: &[Source<'_>],
    read: examples::Read<'_>,
) -> Vec<Result<Documentation, IncludeError>> {
    (TEXTS.documentation(root, Wants::Inputs, files, read)).unwrap_or_else(|why| panic!("{why}"))
}

/// The doc tests of the module `module` with the source `text`, which
/// includes no file.
///
/// # Panics
/// The stage fails, or the text has an include line.
#[must_use]
pub fn doc_tests(module: &str, text: &str) -> Vec<DocTest> {
    // Most texts have none, and asking the stage costs a job.
    if !text.contains("```") {
        return Vec::new();
    }
    let source = Source {
        file: module,
        module,
        text,
    };
    let read = &mut |_: &str| Err("no file to include".to_owned());
    match documentation_of("package", &[source], read).pop() {
        Some(Ok(found)) => found.tests,
        other => panic!("{module}: {other:?}"),
    }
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

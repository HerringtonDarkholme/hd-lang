//! The stages in a test process, each in a Node process (`node` on PATH)
//! which its first job starts: the `lex` stage for `hd_base::syntax::names`,
//! the front, optimizer and code stages for the driver
//! (`hd_driver::selfhost::embedded`, which runs them on Wasmtime when it is
//! built with it), the host bindings' generators, the ABI model's program,
//! the one that prints a body and the runners of the stage cases and of the
//! conformance suite.
//!
//! Each stage is verified against `hd-stages.manifest` (`StageDir::dev`) and
//! copied once to an immutable hash-named file in `$TMPDIR/hd-test-stages/`,
//! so a concurrent `scripts/build-stages.sh` replacing `target/stages/*.wasm`
//! never swaps the bytes Node opens at the first job.
//!
//! cost: one start of Node in a test process that parses or links, one per
//! thread that optimizes at once, and one compile of each stage in it; per link
//! two instances of the code stage.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;

use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::{NodeStages, publish};
use crate::{Front, Program, StageDir, StageRunner, Texts};

/// The runner of the driver's stages, and each one's manifest digest.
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
    /// cost: one manifest lookup per stage.
    #[must_use]
    pub fn on(runner: Arc<dyn StageRunner>) -> Embedded {
        let dir = StageDir::dev().unwrap_or_else(|why| panic!("{why}"));
        let hash = |p: Program| dir.hash(p).unwrap_or_else(|why| panic!("{why}"));
        Embedded {
            runner,
            front: hash(Program::Front),
            opt: hash(Program::Opt),
            code: hash(Program::Code),
        }
    }
}

/// Copies the verified module of `program` from `stages` to an immutable
/// hash-named file in `dir`, so every test process shares the file and a later
/// edit of `stages` never changes what Node opens.
fn written_in(stages: &StageDir, dir: &Path, program: Program) -> Result<PathBuf, String> {
    let hash = stages.hash(program)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let module = dir.join(program.wasm_file(hash));
    if !module.is_file() {
        publish(&module, &stages.read(program)?)?;
    }
    Ok(module)
}

/// Writes the verified module of `program` where every test process finds it,
/// and gives its file and its folder.
fn written(program: Program) -> Result<(PathBuf, PathBuf), String> {
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    let module = written_in(StageDir::dev()?, &dir, program)?;
    Ok((module, dir))
}

fn start(programs: &[Program]) -> Result<NodeStages, String> {
    let dir = std::env::temp_dir().join("hd-test-stages");
    let stages = StageDir::dev()?;
    let paths = programs
        .iter()
        .map(|&p| Ok((p, written_in(stages, &dir, p)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let modules: Vec<_> = paths.iter().map(|(p, path)| (*p, path.as_path())).collect();
    Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
}

/// The stages that every build of the driver runs, on Node, and the `lex`
/// stage, which finds its modules.
///
/// # Panics
/// The stage's file cannot be read or written.
#[must_use]
pub fn embedded() -> &'static Embedded {
    static STAGES: OnceLock<Embedded> = OnceLock::new();
    STAGES.get_or_init(|| {
        let runner = start(&[Program::Front, Program::Opt, Program::Code, Program::Lex])
            .unwrap_or_else(|why| panic!("{why}"));
        Embedded::on(Arc::new(runner))
    })
}

/// Starts the package stage.
///
/// # Errors
/// As [`embedded`] panics, and as the stage's start.
pub fn packages() -> Result<Box<dyn Front>, String> {
    static STAGE: Runner = Runner(Program::Packages, OnceLock::new());
    STAGE.tool()
}

/// The generators of the host bindings, on a Node process of their own.
///
/// # Panics
/// As [`embedded`].
#[must_use]
pub fn host_abi() -> HostAbi {
    static STAGE: Runner = Runner(Program::HostAbi, OnceLock::new());
    HostAbi::new(STAGE.tool().unwrap_or_else(|why| panic!("{why}")))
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
    let (module, dir) = written(Program::AbiModel)?;
    let stages = NodeStages::new(
        &[(Program::AbiModel, module.as_path())],
        &dir,
        OsStr::new("node"),
        |_| (),
    );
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
    static STAGE: Runner = Runner(Program::TirView, OnceLock::new());
    String::from_utf8(STAGE.run(body, fields)?).map_err(|e| e.to_string())
}

/// The runner of the stage cases (`selfhost/src/bin/cases_stage.hd`).
pub static CASES: Runner = Runner(Program::Cases, OnceLock::new());

/// The runner of the conformance suite
/// (`selfhost/src/bin/conformance_stage.hd`).
pub static CONFORMANCE: Runner = Runner(Program::Conformance, OnceLock::new());

/// A program that runs a suite of tests, whose jobs and answers are JSON.
pub struct Runner(Program, OnceLock<Result<NodeStages, String>>);

impl Runner {
    fn tool(&self) -> Result<Box<dyn Front>, String> {
        self.1
            .get_or_init(|| start(&[self.0]))
            .as_ref()
            .map_err(Clone::clone)?
            .tool(self.0)
    }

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
        answer(&mut *self.tool()?, job, serve)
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
    static STAGE: Runner = Runner(Program::Edit, OnceLock::new());
    let [answer, ..] = STAGE.tool()?.run(job, serve)?;
    answer.ok_or("the stage gave no answer".to_owned())
}

static TEXTS: Texts = Texts::new(|| {
    static STAGE: Runner = Runner(Program::Lex, OnceLock::new());
    STAGE.tool()
});

/// Gives `hd_base::syntax` the `lex` stage, in a test whose subject calls it.
pub fn install_lexer() {
    hd_base::syntax::install_lexer(hd_base::syntax::Lexer {
        modules: |job, ask| TEXTS.modules(job, ask),
        reports: |job, ask| TEXTS.reports(job, ask),
        places: |job, ask| TEXTS.places(job, ask),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replacing a stage file in `StageDir` after verification (and before
    /// Node opens it at the first job) never runs the replacement: Node opens
    /// the immutable hash-named copy.
    #[test]
    fn node_does_not_run_stage_replaced_after_verification() {
        let root =
            std::env::temp_dir().join(format!("hd-testing-node-hash-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let stage_dir = root.join("stages");
        let cache_dir = root.join("cache");
        StageDir::dev()
            .expect("checkout stages")
            .copy_to(&stage_dir, &[Program::Lex], "")
            .expect("copy lex stage");
        let opened = StageDir::open(&stage_dir, None, "test").expect("open stage dir");
        let copied = written_in(&opened, &cache_dir, Program::Lex).expect("copy verified stage");
        // Overwrite the source stage file before Node ever starts.
        std::fs::write(stage_dir.join("lex.wasm"), b"not wasm").expect("replace lex.wasm");
        let stages = NodeStages::new(
            &[(Program::Lex, copied.as_path())],
            &cache_dir,
            OsStr::new("node"),
            |_| (),
        );
        let mut tool = stages.tool(Program::Lex).expect("start lex on Node");
        let mut job = vec![0u8; 16];
        job.push(b'r');
        let [answer, ..] = tool
            .run(job, &mut |_| Vec::new())
            .expect("run verified hash-named copy");
        assert!(answer.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}

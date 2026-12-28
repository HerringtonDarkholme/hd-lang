//! Stages in a test process on Node, loaded directly from [`StageDir::dev`]
//! (`HD_STAGES` or `target/stages/`) and verified against `hd-stages.manifest`.

use std::ffi::OsStr;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;

use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::NodeStages;
use crate::{Front, Program, StageDir, StageRunner, Texts};

/// The runner of the driver's stages, and each one's manifest digest.
pub struct Embedded {
    pub runner: Arc<dyn StageRunner>,
    pub front: Hash128,
    pub opt: Hash128,
    pub code: Hash128,
}

impl Embedded {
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

fn start(programs: &[Program]) -> Result<NodeStages, String> {
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stages = StageDir::dev()?;
    let paths = programs
        .iter()
        .map(|&p| {
            let _ = stages.read(p)?;
            Ok((p, stages.path(p)))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let modules: Vec<_> = paths.iter().map(|(p, path)| (*p, path.as_path())).collect();
    Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
}

#[must_use]
pub fn embedded() -> &'static Embedded {
    static STAGES: OnceLock<Embedded> = OnceLock::new();
    STAGES.get_or_init(|| {
        let runner = start(&[Program::Front, Program::Opt, Program::Code, Program::Lex])
            .unwrap_or_else(|why| panic!("{why}"));
        Embedded::on(Arc::new(runner))
    })
}

pub fn packages() -> Result<Box<dyn Front>, String> {
    static STAGE: Runner = Runner(Program::Packages, OnceLock::new());
    STAGE.tool()
}

#[must_use]
pub fn host_abi() -> HostAbi {
    static STAGE: Runner = Runner(Program::HostAbi, OnceLock::new());
    HostAbi::new(STAGE.tool().unwrap_or_else(|why| panic!("{why}")))
}

pub fn abi_model(sources: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut job = Vec::new();
    number(&mut job, sources.len());
    for (path, text) in sources {
        block(&mut job, path.as_bytes());
        block(&mut job, text.as_bytes());
    }
    let answered = answer(
        &mut *start(&[Program::AbiModel])?.tool(Program::AbiModel)?,
        job,
        &mut |_| Vec::new(),
    )?;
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

pub fn tir_view(body: Vec<u8>, fields: &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Result<String, String> {
    static STAGE: Runner = Runner(Program::TirView, OnceLock::new());
    String::from_utf8(STAGE.run(body, fields)?).map_err(|e| e.to_string())
}

pub static CASES: Runner = Runner(Program::Cases, OnceLock::new());
pub static CONFORMANCE: Runner = Runner(Program::Conformance, OnceLock::new());

pub struct Runner(Program, OnceLock<Result<NodeStages, String>>);

impl Runner {
    fn tool(&self) -> Result<Box<dyn Front>, String> {
        self.1
            .get_or_init(|| start(&[self.0]))
            .as_ref()
            .map_err(Clone::clone)?
            .tool(self.0)
    }

    pub fn run(
        &self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        answer(&mut *self.tool()?, job, serve)
    }
}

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

pub fn install_lexer() {
    hd_base::syntax::install_lexer(hd_base::syntax::Lexer {
        modules: |job, ask| TEXTS.modules(job, ask),
        reports: |job, ask| TEXTS.reports(job, ask),
        places: |job, ask| TEXTS.places(job, ask),
    });
}

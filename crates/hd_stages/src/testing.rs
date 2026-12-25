//! The embedded stages in a test process, for `hd_syntax::parse` and for the
//! driver (`hd_driver::selfhost`): one Node process, `node` on PATH, which
//! the first text or link starts.
//!
//! cost: one start of Node in a test process that parses or links; per text
//! one instance of the syntax stage, about 0.5 ms, whose memory goes with
//! it, and per link one of the linker.

use std::ffi::OsStr;
use std::sync::{Arc, OnceLock};

use hd_base::Hash128;
use hd_syntax::Parse;

use crate::node::{NodeStages, publish};
use crate::{Program, StageRunner as _};

/// The embedded stages a test process runs.
pub struct Embedded {
    pub runner: Arc<NodeStages>,
    /// Each stage's name and the key of its module.
    keys: Vec<(&'static str, Hash128)>,
}

impl Embedded {
    /// The key of the module of the stage `name`, when it is one of them.
    #[must_use]
    pub fn key(&self, name: &str) -> Option<Hash128> {
        self.keys.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
    }
}

/// The embedded stages of a build, on one runner.
///
/// # Panics
/// The build does not hold them (`scripts/build-stages.sh`), or their files
/// cannot be written.
#[must_use]
pub fn embedded() -> &'static Embedded {
    static STAGES: OnceLock<Embedded> = OnceLock::new();
    STAGES.get_or_init(|| start().unwrap_or_else(|why| panic!("{why}")))
}

fn start() -> Result<Embedded, String> {
    // Every test process shares the files, which their bytes name.
    let dir = std::env::temp_dir().join("hd-test-stages");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut modules = Vec::new();
    let mut keys = Vec::new();
    for (program, wasm) in [
        (Program::Syntax, crate::SYNTAX?),
        (Program::Link, crate::LINK?),
    ] {
        let name = program.name();
        let key = hd_base::hash128(wasm);
        let module = dir.join(format!("{name}-{:032x}.wasm", key.0));
        if !module.is_file() {
            publish(&module, wasm)?;
        }
        modules.push((program, module));
        keys.push((name, key));
    }
    let modules: Vec<_> = modules.iter().map(|(p, m)| (*p, m.as_path())).collect();
    let runner = NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ());
    Ok(Embedded {
        runner: Arc::new(runner),
        keys,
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

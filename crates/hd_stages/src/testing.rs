//! The stages that tests in Rust run, each in a Node process (`node` on PATH)
//! which its first job starts: the one that keeps the compile cache, the host
//! bindings' generators and the ABI model's program.
//!
//! Each stage is verified against `hd-stages.manifest` (`StageDir::dev`) and
//! copied once to an immutable hash-named file in `$TMPDIR/hd-test-stages/`,
//! so a concurrent `scripts/build-stages.sh` replacing `target/stages/*.wasm`
//! never swaps the bytes Node opens at the first job.
//!
//! cost: one start of Node and one compile of the stage in a test process that
//! asks for it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::host_abi::{HostAbi, answer, block, number};
use crate::node::{NodeStages, publish};
use crate::{Front, Program, StageDir, StageRunner as _};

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

/// The stage that keeps the compile cache, for `hd_cache`'s own tests.
///
/// # Errors
/// The stage failed to start.
pub fn cache() -> Result<crate::Answering, String> {
    static STAGE: Runner = Runner(Program::Cache, OnceLock::new());
    STAGE.tool().map(crate::answering)
}

/// The generators of the host bindings, on a Node process of their own.
///
/// # Panics
/// The stage's file cannot be read or written.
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
/// As [`host_abi`], or the program gives something else.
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

/// A program on a Node process that its first job starts.
struct Runner(Program, OnceLock<Result<NodeStages, String>>);

impl Runner {
    fn tool(&self) -> Result<Box<dyn Front>, String> {
        let start = || {
            let (module, dir) = written(self.0)?;
            let modules = [(self.0, module.as_path())];
            Ok(NodeStages::new(&modules, &dir, OsStr::new("node"), |_| ()))
        };
        self.1
            .get_or_init(start)
            .as_ref()
            .map_err(Clone::clone)?
            .tool(self.0)
    }
}

/// The next length of the program's answer: seven bits a byte, low first.
fn length(rest: &mut &[u8]) -> usize {
    usize::try_from(hd_base::leb::take(rest, 32).expect("a whole length")).expect("fits usize")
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
            .copy_to(&stage_dir, &[Program::Driver], "")
            .expect("copy driver stage");
        let opened = StageDir::open(&stage_dir, None, "test").expect("open stage dir");
        let copied = written_in(&opened, &cache_dir, Program::Driver).expect("copy verified stage");
        // Overwrite the source stage file before Node ever starts.
        std::fs::write(stage_dir.join("driver.wasm"), b"not wasm").expect("replace driver.wasm");
        let stages = NodeStages::new(
            &[(Program::Driver, copied.as_path())],
            &cache_dir,
            OsStr::new("node"),
            |_| (),
        );
        let mut tool = stages.tool(Program::Driver).expect("start driver on Node");
        let mut job = vec![0u8; 41];
        job.push(b'u');
        let [answer, ..] = tool
            .run(job, &mut |_| Vec::new())
            .expect("run verified hash-named copy");
        assert!(answer.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Where a linked module's code stands in the sources of its build
//! (`docs/compiler/back-half.md` §13.8 "Positions"): `selfhost/src/diag/frames.hd`
//! finds that, and here is what it asks of the build.

use std::sync::Arc;

use hd_base::wire::Writer;
use hd_base::{BuildProfile, HashMap};

use crate::CacheSection;

/// What a build knows of the bodies in its modules, for as long as a panic
/// may ask for it.
pub struct Positions {
    modules: HashMap<String, Arc<Module>>,
    /// The test cases' names, each by its body's path.
    cases: Vec<(String, String)>,
    profile: BuildProfile,
}

/// The modules of the programs that one command builds, each kept once: the
/// unit-test program, every integration test and every doc test read the same
/// std modules.
#[derive(Default)]
pub struct PositionPool(HashMap<String, Vec<Arc<Module>>>);

/// One module as a run saw it.
#[derive(PartialEq, Eq)]
struct Module {
    /// Its path as its declarations print.
    printed: String,
    file: String,
    /// The names of its bodies' frames, a section of its `check` entry.
    frames: CacheSection,
    /// How many code lines the file has, and the line of each.
    code_lines: Arc<[u8]>,
}

/// How a file's name shows (`hd_project` gives a dependency's its package).
pub type Show<'a> = &'a dyn Fn(&str) -> String;

/// What a job gives (`placed` of `selfhost/src/diag/frames.hd`).
#[derive(Clone, Copy)]
enum Want {
    Section = 1,
    Classes = 2,
    Sites = 3,
}

impl Positions {
    pub(crate) fn new(pool: &mut PositionPool, output: &crate::Output) -> Self {
        let mut modules = HashMap::default();
        for (m, path) in output.modules.iter().enumerate() {
            let check = output.checks[m].as_ref().and_then(|check| check.get(7));
            let (Some(frames), Some(code_lines)) = (check, output.code_lines.get(m)) else {
                continue;
            };
            let new = Module {
                printed: output.printed[m].clone(),
                file: output.files[m].clone(),
                frames: frames.clone(),
                code_lines: Arc::clone(code_lines),
            };
            let same = pool.0.entry(path.clone()).or_default();
            let kept = same.iter().find(|known| ***known == new).cloned();
            let module = kept.unwrap_or_else(|| {
                same.push(Arc::new(new));
                Arc::clone(&same[same.len() - 1])
            });
            modules.entry(path.clone()).or_insert(module);
        }
        Self {
            modules,
            cases: output.test_bodies.clone(),
            profile: output.profile,
        }
    }

    /// The section `hd.positions` of the module `wasm`, which a panic's report
    /// reads (`selfhost/src/diag/line_table.hd`).
    ///
    /// # Errors
    /// The stage failed.
    pub fn section(&self, wasm: &[u8], show: Show<'_>) -> Result<Vec<u8>, String> {
        self.job(Want::Section, wasm, "", show)
    }

    /// A letter for each function of the module `wasm`, by which a property's
    /// failure finds its origin (`std-testing.prop.origin`).
    ///
    /// # Errors
    /// The stage failed.
    pub fn classes(&self, wasm: &[u8]) -> Result<String, String> {
        let classes = self.job(Want::Classes, wasm, "", &str::to_owned)?;
        String::from_utf8(classes).map_err(|e| e.to_string())
    }

    /// The section `hd.count.sites` of a checked build's module `wasm`, or
    /// nothing where it counts nothing. `label` names the file `main.hd` when
    /// it is not empty.
    ///
    /// # Errors
    /// The stage failed.
    pub fn sites(&self, wasm: &[u8], label: &str) -> Result<Vec<u8>, String> {
        self.job(Want::Sites, wasm, label, &str::to_owned)
    }

    fn job(&self, want: Want, wasm: &[u8], label: &str, show: Show<'_>) -> Result<Vec<u8>, String> {
        let mut w = Writer::default();
        w.u8(want as u8);
        w.u8(match self.profile {
            BuildProfile::Checked => 2,
            BuildProfile::Release => 4,
        });
        w.str(label);
        w.len_of(&self.cases);
        for (body, name) in &self.cases {
            w.str(body);
            w.str(name);
        }
        put_tables(&mut w.bytes, wasm);
        hd_base::syntax::places(&w.bytes, &mut |ask| {
            let path = std::str::from_utf8(ask).ok();
            let path = path.and_then(|ask| ask.strip_prefix("module "));
            let module = path.and_then(|path| self.modules.get(path));
            module.map_or_else(Vec::new, |module| module.answer(show))
        })
    }
}

/// Puts `wasm` without its code and its data, the most of it: the stage reads
/// its custom sections alone.
///
/// cost: one step for each section, and a copy of those.
fn put_tables(out: &mut Vec<u8>, wasm: &[u8]) {
    const HEAD: usize = 8;
    out.extend_from_slice(wasm.get(..HEAD).unwrap_or(wasm));
    let mut at = HEAD;
    while let Some(&id) = wasm.get(at) {
        let start = at;
        at += 1;
        let size = hd_base::leb::get(wasm, &mut at, 32).and_then(|size| usize::try_from(size).ok());
        // What is cut is cut for the stage too, which says so.
        let end = size.map_or(wasm.len(), |size| at.saturating_add(size).min(wasm.len()));
        if id == 0 {
            out.extend_from_slice(&wasm[start..end]);
        }
        at = end;
    }
}

impl Module {
    fn answer(&self, show: Show<'_>) -> Vec<u8> {
        let mut w = Writer::default();
        w.str(&self.printed);
        w.str(&show(&self.file));
        w.blob(&self.frames);
        w.bytes.extend_from_slice(&self.code_lines);
        w.bytes
    }
}

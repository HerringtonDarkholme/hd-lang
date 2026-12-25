//! The stages of the page's compiler, for a build and for the editor's
//! documentation: modules that `hd_stages` holds packed, which the page runs
//! beside this one (`compiler-host.ts`), since a Wasm module cannot run
//! another.

use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_stages::{Given, Program, packed};
use hd_syntax::columns::{Columns, Syntax};

/// Runs a fresh instance of the stage `module` on an input: the page's
/// answer, in `Answer`'s form.
pub type Run = fn(module: &'static [u8], input: &[u8]) -> Vec<u8>;

/// What the page does for a stage.
#[derive(Clone, Copy)]
pub struct Host {
    pub text: Run,
    /// Starts an instance of a module that takes jobs, and gives its number.
    pub start: fn(module: &'static [u8]) -> u32,
    /// Runs a job on an instance, whose questions the last argument answers.
    pub job: RunJob,
    /// Drops an instance.
    pub close: fn(instance: u32),
}

type RunJob = fn(instance: u32, job: &[u8], serve: &mut dyn FnMut(&[u8]) -> Vec<u8>) -> Vec<u8>;

struct Page {
    host: Host,
}

/// Selects the stages and the page that runs them for the rest of the
/// process.
///
/// # Errors
/// Some are selected already.
pub fn install(host: Host) -> Result<(), String> {
    let stages = [
        (Ported::Syntax, packed::PAGE_SYNTAX),
        (Ported::Opt, packed::PAGE_OPT),
        (Ported::Code, packed::CODE),
    ];
    if !select(host.text) {
        return Err("a page is selected already".to_owned());
    }
    let keys = stages.map(|(stage, module)| (stage, hd_base::hash128(module)));
    selfhost::install(Arc::new(Page { host }), &keys)
}

/// An instance that takes jobs, in the page's keeping.
struct Running {
    host: Host,
    instance: u32,
}

impl Front for Running {
    /// cost: the stage's work, and two copies of the job, of each question
    /// and answer, and of each column.
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        columns(given, &(self.host.job)(self.instance, &job, serve))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        (self.host.close)(self.instance);
    }
}

static RUN: OnceLock<Run> = OnceLock::new();

/// Has `run` run the documentation's stage, unless a page is selected
/// already. Native tests, whose parser is Rust's, select only this.
pub fn select(run: Run) -> bool {
    RUN.set(run).is_ok()
}

/// The answer of the documentation's stage to `job`
/// (`hd_lsp::documentation`).
///
/// # Errors
/// No page is selected, or the stage failed.
pub fn documentation(job: &[u8]) -> Result<Vec<u8>, String> {
    let run = RUN.get().ok_or_else(|| absent("doc"))?;
    answered("doc", &run(packed::PAGE_DOC, job))
}

impl StageRunner for Page {
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        let answer = (self.host.text)(packed::PAGE_SYNTAX, source.as_bytes());
        let given = Given::Syntax(Box::new(Columns::new(source.as_bytes())));
        match columns(given, &answer)? {
            Given::Syntax(columns) => columns.finish().map_err(|e| e.0),
            // ruled out: a job's columns stay the kind it was given.
            Given::Unit(_) => Err("a text's columns are a unit's".to_owned()),
        }
    }

    fn code(&self) -> Result<Box<dyn Front>, String> {
        let run = self.host.text;
        Ok(Box::new(Code { run }))
    }

    fn front(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("front"))
    }

    fn check(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("check"))
    }

    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let mut running = Running {
            host: self.host,
            instance: (self.host.start)(packed::PAGE_OPT),
        };
        let none = Given::Unit(Box::default());
        running.run(settings, none, &mut |_| Vec::new())?;
        Ok(Box::new(running))
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        Err(absent(program.name()))
    }
}

/// The code stage, whose instance the page starts for each job: it keeps
/// nothing from one that a later one needs, as a page's link has no crew
/// (`hd_driver::selfhost`).
struct Code {
    run: Run,
}

impl Front for Code {
    fn run(
        &mut self,
        job: Vec<u8>,
        _: Given,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let mut columns = Box::<hd_stages::UnitColumns>::default();
        columns[0] = Some(answered("code", &(self.run)(packed::CODE, &job))?);
        Ok(Given::Unit(columns))
    }
}

fn absent(stage: &str) -> String {
    format!("the page's compiler has no `{stage}` stage")
}

/// A column of an answer: its tag, its element width and its bytes.
type Part<'a> = (u32, u32, &'a [u8]);

/// The columns of an answer (the page's `Answer`), or why the stage failed.
/// cost: O(the answer's columns).
fn parts(answer: &[u8]) -> Result<Vec<Part<'_>>, String> {
    let cut = || "the page cut a stage's answer short".to_owned();
    let (&status, mut rest) = answer.split_first().ok_or_else(cut)?;
    if status != 0 {
        return Err(String::from_utf8_lossy(rest).into_owned());
    }
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let (head, after) = rest.split_first_chunk::<12>().ok_or_else(cut)?;
        let (words, _) = head.as_chunks::<4>();
        let [tag, width, len] = [0, 1, 2].map(|k| u32::from_le_bytes(words[k]));
        let (bytes, after) = after.split_at_checked(len as usize).ok_or_else(cut)?;
        rest = after;
        parts.push((tag, width, bytes));
    }
    Ok(parts)
}

/// The one column of the answer of `stage`, which gives no other.
fn answered(stage: &str, answer: &[u8]) -> Result<Vec<u8>, String> {
    match parts(answer)?[..] {
        [(1, 1, given)] => Ok(given.to_vec()),
        _ => Err(format!("the {stage} stage gave no answer")),
    }
}

/// `given` with the columns of an answer, or why the stage failed.
/// cost: one pass over the answer and one copy of each column.
fn columns(given: Given, answer: &[u8]) -> Result<Given, String> {
    let mut given = Ok(given);
    for (tag, width, bytes) in parts(answer)? {
        // No column is 255 bytes wide, so `take` refuses it.
        let width = u8::try_from(width).unwrap_or(u8::MAX);
        hd_stages::columns::take(&mut given, tag, width, bytes);
    }
    given
}

#[cfg(test)]
mod tests {
    use hd_stages::Given;
    use hd_syntax::columns::Columns;

    use super::answered;

    fn columns(answer: &[u8]) -> Result<Given, String> {
        super::columns(Given::Syntax(Box::new(Columns::new(b""))), answer)
    }

    #[test]
    fn an_answer_the_page_cut_or_a_stage_that_failed_is_an_error() {
        let why = |answer: &[u8]| columns(answer).err().expect("an error");
        assert_eq!(why(b"\x01out of memory"), "out of memory");
        assert!(why(b"").contains("cut"));
        assert!(why(b"\0abc").contains("cut"));
        let head = |words: [u32; 3]| {
            let mut answer = vec![0];
            answer.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            answer
        };
        assert!(why(&head([1, 1, 5])).contains("cut"));
        assert!(why(&head([99, 1, 0])).contains("tag 99"));
        assert!(why(&head([1, 3, 0])).contains("width 3"));
        assert!(columns(&[0]).is_ok());
        let answer = [head([1, 1, 2]), vec![7, 8]].concat();
        assert_eq!(answered("code", &answer), Ok(vec![7, 8]));
        assert!(answered("code", &[0]).is_err());
    }
}

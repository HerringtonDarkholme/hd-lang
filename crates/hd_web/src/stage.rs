//! The stages of the page's compiler, for a build and for the editor's
//! documentation: modules that `hd_stages` holds packed, which the page runs
//! beside this one (`compiler-host.ts`), since a Wasm module cannot run
//! another.

use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_stages::{Given, Program};
use hd_syntax::columns::{Columns, Syntax};

/// Runs the stage `module` on an input: the page's answer, `stageAnswer`'s.
pub type Run = fn(module: &'static [u8], input: &[u8]) -> Vec<u8>;

struct Page {
    syntax: &'static [u8],
    code: &'static [u8],
    run: Run,
}

/// Selects the stages and the page that runs them for the rest of the
/// process.
///
/// # Errors
/// Some are selected already.
pub fn install(run: Run) -> Result<(), String> {
    let (syntax, code) = (hd_stages::packed::PAGE_SYNTAX, hd_stages::packed::CODE);
    let page = Arc::new(Page { syntax, code, run });
    if !select(run) {
        return Err("a page is selected already".to_owned());
    }
    selfhost::install(
        page,
        &[
            (Ported::Syntax, hd_base::hash128(syntax)),
            (Ported::Code, hd_base::hash128(code)),
        ],
    )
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
/// This build has no stage, or it failed.
pub fn documentation(job: &[u8]) -> Result<Vec<u8>, String> {
    let run = RUN.get().ok_or_else(|| absent("doc"))?;
    answered("doc", &run(hd_stages::packed::PAGE_DOC, job))
}

impl StageRunner for Page {
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        let answer = (self.run)(self.syntax, source.as_bytes());
        columns(source.as_bytes(), &answer)?
            .finish()
            .map_err(|e| e.0)
    }

    fn code(&self) -> Result<Box<dyn Front>, String> {
        let (run, module) = (self.run, self.code);
        Ok(Box::new(Code { run, module }))
    }

    fn front(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("front"))
    }

    fn check(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("check"))
    }

    fn opt(&self, _: Vec<u8>) -> Result<Box<dyn Front>, String> {
        Err(absent("opt"))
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
    module: &'static [u8],
}

impl Front for Code {
    fn run(
        &mut self,
        job: Vec<u8>,
        _: Given,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let mut columns = Box::<hd_stages::UnitColumns>::default();
        columns[0] = Some(answered("code", &(self.run)(self.module, &job))?);
        Ok(Given::Unit(columns))
    }
}

fn absent(stage: &str) -> String {
    format!("the page's compiler has no `{stage}` stage")
}

/// A column of an answer: its tag, its element width and its bytes.
type Part<'a> = (u32, u32, &'a [u8]);

/// The columns of an answer (`stageAnswer`'s form), or why the stage failed.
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

/// The columns of a syntax stage's answer for `source`.
/// cost: one pass over the answer and one copy of each column.
fn columns(source: &[u8], answer: &[u8]) -> Result<Columns, String> {
    let mut given = Ok(Given::Syntax(Box::new(Columns::new(source))));
    for (tag, width, bytes) in parts(answer)? {
        // No column is 255 bytes wide, so `take` refuses it.
        let width = u8::try_from(width).unwrap_or(u8::MAX);
        hd_stages::columns::take(&mut given, tag, width, bytes);
    }
    match given? {
        Given::Syntax(columns) => Ok(*columns),
        // ruled out: a job's columns stay the kind it was given.
        Given::Unit(_) => Err("a text's columns are a unit's".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{answered, columns};

    #[test]
    fn an_answer_the_page_cut_or_a_stage_that_failed_is_an_error() {
        let why = |answer: &[u8]| columns(b"", answer).err().expect("an error");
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
        assert!(columns(b"", &[0]).is_ok());
        let answer = [head([1, 1, 2]), vec![7, 8]].concat();
        assert_eq!(answered("code", &answer), Ok(vec![7, 8]));
        assert!(answered("code", &[0]).is_err());
    }
}

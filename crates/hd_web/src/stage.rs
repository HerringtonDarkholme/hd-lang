//! The stages of the page's compiler, for the syntax and for the editor's
//! documentation: modules that `hd_stages` holds, which the page runs
//! beside this one (`compiler-host.ts`), since a Wasm module cannot run
//! another.

use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_syntax::columns::{Column, Columns, Syntax, Tag};

/// Runs the stage `module` on a text: the page's answer, `stageAnswer`'s.
pub type Run = fn(module: &[u8], source: &[u8]) -> Vec<u8>;

struct Page {
    module: &'static [u8],
    run: Run,
}

/// Selects the syntax stage and the page that runs it for the rest of the
/// process.
///
/// # Errors
/// This build has no stage, or one is selected already.
pub fn install(run: Run) -> Result<(), String> {
    let module = hd_stages::PAGE_SYNTAX?;
    let page = Arc::new(Page { module, run });
    if !select(run) {
        return Err("a page is selected already".to_owned());
    }
    selfhost::install(page, &[(Ported::Syntax, hd_base::hash128(module))])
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
    let answer = run(hd_stages::PAGE_DOC?, job);
    let mut found = None;
    parts(&answer, |_, _, bytes| {
        found = Some(bytes.to_vec());
        Ok(())
    })?;
    found.ok_or_else(|| "the documentation's stage gave no answer".to_owned())
}

impl StageRunner for Page {
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        let answer = (self.run)(self.module, source.as_bytes());
        columns(source.as_bytes(), &answer)?
            .finish()
            .map_err(|e| e.0)
    }

    fn emit(&self, _: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        Err(absent("emit"))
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

    fn format(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("fmt"))
    }

    fn doc(&self) -> Result<Box<dyn Front>, String> {
        Err(absent("doc"))
    }
}

fn absent(stage: &str) -> String {
    format!("the page's compiler has no `{stage}` stage")
}

/// Gives `each` the tag, the element width and the bytes of each column of
/// an answer (`stageAnswer`'s form), or says why the stage failed.
fn parts(
    answer: &[u8],
    mut each: impl FnMut(u32, u32, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let cut = || "the page cut a stage's answer short".to_owned();
    let (&status, mut rest) = answer.split_first().ok_or_else(cut)?;
    if status != 0 {
        return Err(String::from_utf8_lossy(rest).into_owned());
    }
    while !rest.is_empty() {
        let (head, after) = rest.split_first_chunk::<12>().ok_or_else(cut)?;
        let (words, _) = head.as_chunks::<4>();
        let [tag, width, len] = [0, 1, 2].map(|k| u32::from_le_bytes(words[k]));
        let (bytes, after) = after.split_at_checked(len as usize).ok_or_else(cut)?;
        rest = after;
        each(tag, width, bytes)?;
    }
    Ok(())
}

/// The columns of an answer, or why the stage failed.
/// cost: one pass over the answer and one copy of each column.
fn columns(source: &[u8], answer: &[u8]) -> Result<Columns, String> {
    let mut columns = Columns::new(source);
    parts(answer, |tag, width, bytes| {
        let tag = Tag::of(tag)
            .ok_or_else(|| format!("the stage gave column tag {tag}, which is no column"))?;
        let put = match width {
            1 => columns.put(tag, Column::Bytes(bytes)),
            2 => {
                let (halves, _) = bytes.as_chunks::<2>();
                let halves: Vec<u16> = halves.iter().map(|b| u16::from_le_bytes(*b)).collect();
                columns.put(tag, Column::Halves(&halves))
            }
            4 => {
                let (words, _) = bytes.as_chunks::<4>();
                let words: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
                columns.put(tag, Column::Words(&words))
            }
            _ => return Err(format!("the stage gave a column of width {width}")),
        };
        put.map_err(|e| e.0)
    })?;
    Ok(columns)
}

#[cfg(test)]
mod tests {
    use super::columns;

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
    }
}

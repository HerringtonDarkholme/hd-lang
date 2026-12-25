//! The stages of the page's compiler, the parser and the linker: the modules
//! that `hd_stages` holds, which the page runs beside this one
//! (`compiler-host.ts`), since a Wasm module cannot run another.

use std::sync::Arc;

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_syntax::columns::{Column, Columns, Syntax, Tag};

/// Runs the stage `module` on a text or a request: the page's answer,
/// `stageAnswer`'s.
pub type Run = fn(module: &[u8], source: &[u8]) -> Vec<u8>;

struct Page {
    syntax: &'static [u8],
    link: &'static [u8],
    run: Run,
}

/// Selects the stages.
///
/// # Errors
/// This build lacks one.
pub fn install(run: Run) -> Result<(), String> {
    let (syntax, link) = (hd_stages::PAGE_SYNTAX?, hd_stages::LINK?);
    let keys = [(Ported::Syntax, syntax), (Ported::Link, link)]
        .map(|(stage, module)| (stage, hd_base::hash128(module)));
    selfhost::install(Arc::new(Page { syntax, link, run }), &keys);
    Ok(())
}

impl StageRunner for Page {
    fn syntax(&self, source: &Arc<str>) -> Result<Option<Syntax>, String> {
        let answer = (self.run)(self.syntax, source.as_bytes());
        columns(source.as_bytes(), &answer)?
            .finish()
            .map_err(|e| e.0)
    }

    fn emit(&self, _: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        Err(absent("emit"))
    }

    fn link(&self, request: &Arc<[u8]>) -> Result<Vec<u8>, String> {
        // Its one column is its answer.
        match given(&(self.run)(self.link, request))?.as_slice() {
            [(1, 1, answer)] => Ok(answer.to_vec()),
            other => Err(format!("the linker gave {} columns, not 1", other.len())),
        }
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
}

fn absent(stage: &str) -> String {
    format!("the page's compiler has no `{stage}` stage")
}

/// A column a stage gave: its tag, its element width and its bytes.
type Given<'a> = (u32, u32, &'a [u8]);

/// What an answer (`stageAnswer`'s form) holds, or why the stage failed.
fn given(answer: &[u8]) -> Result<Vec<Given<'_>>, String> {
    let cut = || "the page cut a stage's answer short".to_owned();
    let (&status, mut rest) = answer.split_first().ok_or_else(cut)?;
    if status != 0 {
        return Err(String::from_utf8_lossy(rest).into_owned());
    }
    let mut columns = Vec::new();
    while !rest.is_empty() {
        let (head, after) = rest.split_first_chunk::<12>().ok_or_else(cut)?;
        let (words, _) = head.as_chunks::<4>();
        let [tag, width, len] = [0, 1, 2].map(|k| u32::from_le_bytes(words[k]));
        let (bytes, after) = after.split_at_checked(len as usize).ok_or_else(cut)?;
        rest = after;
        columns.push((tag, width, bytes));
    }
    Ok(columns)
}

/// The syntax columns of an answer, or why the stage failed.
/// cost: one pass over the answer and one copy of each column.
fn columns(source: &[u8], answer: &[u8]) -> Result<Columns, String> {
    let mut columns = Columns::new(source);
    for (tag, width, bytes) in given(answer)? {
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
        put.map_err(|e| e.0)?;
    }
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

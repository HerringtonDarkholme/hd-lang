//! The stages of the page's compiler, for a build and for the editor's
//! documentation: one module that `hd_stages` holds packed, which the page runs
//! beside this one (`compiler-host.ts`), since a Wasm module cannot run
//! another.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_stages::{Given, Program, packed};

/// What answers a stage's requests while its job runs.
pub type Serve<'a> = dyn FnMut(&[u8]) -> Vec<u8> + 'a;

/// The first byte of an instance's first job, which names the stage that the
/// one module is for that instance (`selfhost/src/bin/page_stage.hd`).
const FRONT: u8 = 1;
const CODE: u8 = 2;
/// The optimizer's settings follow.
const OPT: u8 = 3;
const MODULES: u8 = 4;

/// What the page does for the compiler's stages.
#[derive(Clone, Copy)]
pub struct Page {
    /// Names an instance of `module`, its place in the unpacked
    /// `packed::FRAME`, that lives until `end`.
    pub start: fn(module: Range<usize>) -> u32,
    /// Has the instance do `job`: the page's answer, in the form of
    /// `compiler-host.ts`'s `Answers`.
    pub job: fn(instance: u32, job: &[u8], serve: &mut Serve<'_>) -> Vec<u8>,
    pub end: fn(instance: u32),
}

/// Selects the stages, on `page`, for the rest of the process.
///
/// # Errors
/// A stage is selected already.
pub fn install(page: Page) -> Result<(), String> {
    document_with(move |job| {
        let none = Given::Unit(Box::default());
        // An answer asks for nothing: its job holds the texts it reads.
        let job = [b"doc ", &*job].concat();
        answered("doc", page.front()?.run(job, none, &mut |_| Vec::new())?)
    });
    // One key for all: the frame holds them.
    let key = hd_base::hash128(packed::FRAME);
    selfhost::install(
        Arc::new(page),
        key,
        &[(Ported::Opt, key), (Ported::Code, key)],
    )
}

type Documentation = dyn Fn(Vec<u8>) -> Result<Vec<u8>, String> + Send + Sync;

static DOCUMENTATION: OnceLock<Box<Documentation>> = OnceLock::new();

/// Has `run` answer the editor's documentation jobs, unless something does
/// already. Native tests, whose front stage a Node process runs, select
/// only this.
pub fn document_with(run: impl Fn(Vec<u8>) -> Result<Vec<u8>, String> + Send + Sync + 'static) {
    let _ = DOCUMENTATION.set(Box::new(run));
}

/// The answer to `job` (`hd_lsp::documentation`), from an instance that ends
/// with it, so hovers do not add to a page's memory.
///
/// # Errors
/// This build has no stage, or it failed.
pub fn documentation(job: &[u8]) -> Result<Vec<u8>, String> {
    let run = DOCUMENTATION.get().ok_or_else(|| absent("doc"))?;
    run(job.to_vec())
}

impl Page {
    /// An instance whose first job is `first`.
    fn resident(self, first: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let mut stage = Resident {
            page: self,
            instance: (self.start)(packed::PAGE),
            failed: None,
        };
        stage.run(first, Given::Unit(Box::default()), &mut |_| Vec::new())?;
        Ok(Box::new(stage))
    }
}

impl StageRunner for Page {
    fn front(&self) -> Result<Box<dyn Front>, String> {
        self.resident(vec![FRONT])
    }

    fn code(&self) -> Result<Box<dyn Front>, String> {
        self.resident(vec![CODE])
    }

    /// The optimizer of the development pipeline alone, which is the only
    /// one the page builds.
    fn opt(&self, mut settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        settings.insert(0, OPT);
        self.resident(settings)
    }

    /// Of the `lex` stage, the part that a build uses: its modules.
    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        match program {
            Program::Lex => Ok(Box::new(Modules(*self))),
            _ => Err(absent(program.name())),
        }
    }
}

/// What finds a build's modules. Each job has an instance that ends with
/// it, so it does not add to a page's memory: an edit that changes no use
/// asks for none.
struct Modules(Page);

impl Front for Modules {
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        self.0.resident(vec![MODULES])?.run(job, given, serve)
    }
}

/// An instance the page holds until this one drops.
struct Resident {
    page: Page,
    instance: u32,
    /// Why an earlier job failed: the instance is of no more use.
    failed: Option<String>,
}

impl Front for Resident {
    fn run(
        &mut self,
        job: Vec<u8>,
        given: Given,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        if let Some(why) = &self.failed {
            return Err(why.clone());
        }
        let answer = (self.page.job)(self.instance, &job, serve);
        taken(given, &answer).inspect_err(|why| self.failed = Some(why.clone()))
    }
}

impl Drop for Resident {
    fn drop(&mut self) {
        (self.page.end)(self.instance);
    }
}

fn absent(stage: &str) -> String {
    format!("the page's compiler has no `{stage}` stage")
}

/// The one column of the answer of `stage`, which gives no other.
fn answered(stage: &str, given: Given) -> Result<Vec<u8>, String> {
    match given {
        Given::Unit(columns) if columns[1..].iter().all(Option::is_none) => {
            let [answer, ..] = *columns;
            answer.ok_or_else(|| format!("the {stage} stage gave no answer"))
        }
        _ => Err(format!("the {stage} stage gave another column")),
    }
}

/// `given` with the columns of an answer (the form of `Answers` in
/// `compiler-host.ts`), or why the stage failed.
/// cost: one pass over the answer and one copy of each column.
fn taken(given: Given, answer: &[u8]) -> Result<Given, String> {
    let mut given = Ok(given);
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

    use super::taken;

    #[test]
    fn an_answer_the_page_cut_or_a_stage_that_failed_is_an_error() {
        let of = |answer: &[u8]| taken(Given::Syntax(Box::new(Columns::new(b""))), answer);
        let why = |answer: &[u8]| of(answer).err().expect("an error");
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
        assert!(of(&[0]).is_ok());
    }
}

//! The stages of the page's compiler, for a build and for the editor: one module that `hd_stages` holds packed, which the page runs
//! beside this one (`compiler-host.ts`), since a Wasm module cannot run
//! another.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use hd_driver::selfhost::{self, Front, Ported, StageRunner};
use hd_stages::{Program, UnitColumns, packed};

/// What answers a stage's requests while its job runs.
pub type Serve<'a> = dyn FnMut(&[u8]) -> Vec<u8> + 'a;

/// The first byte of an instance's first job, which names the stage that the
/// one module is for that instance (`selfhost/src/bin/page_stage.hd`).
const FRONT: u8 = 1;
const CODE: u8 = 2;
/// The optimizer's settings follow.
const OPT: u8 = 3;
const TEXTS: u8 = 4;
/// The last byte of a `TEXTS` job for the playground's wire/editor jobs.
const WEB: u8 = b'w';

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
    edit_with(move |mut job, serve| {
        job.push(WEB);
        answered("lsp", Texts(page).run(job, serve)?)
    });
    // One key for all: the frame holds them.
    let key = hd_base::hash128(packed::FRAME);
    selfhost::install(
        Arc::new(page),
        key,
        &[
            (Ported::Driver, key),
            (Ported::Opt, key),
            (Ported::Code, key),
        ],
    )
}

type Editor = dyn Fn(Vec<u8>, &mut Serve<'_>) -> Result<Vec<u8>, String> + Send + Sync;

static EDITOR: OnceLock<Box<Editor>> = OnceLock::new();

/// Has `run` do the editor's jobs, unless something does already. Native
/// tests, whose front stage a Node process runs, select only this.
pub fn edit_with(
    run: impl Fn(Vec<u8>, &mut Serve<'_>) -> Result<Vec<u8>, String> + Send + Sync + 'static,
) {
    let _ = EDITOR.set(Box::new(run));
}

/// The answer to `job` (`selfhost/src/lsp/page.hd`), during which `serve`
/// answers what it asks, from an instance that ends with it, so hovers do not
/// add to a page's memory.
///
/// # Errors
/// This build has no stage, or it failed.
pub fn editor(job: Vec<u8>, serve: &mut Serve<'_>) -> Result<Vec<u8>, String> {
    let run = EDITOR.get().ok_or_else(|| absent("lsp"))?;
    run(job, serve)
}

impl Page {
    /// An instance whose first job is `first`.
    fn resident(self, first: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let mut stage = Resident {
            page: self,
            instance: (self.start)(packed::PAGE),
            failed: None,
        };
        stage.run(first, &mut |_| Vec::new())?;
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

    /// Of the `driver` stage, what the page uses: top-level compilation,
    /// diagnostic reports, and the programs of a test run.
    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        match program {
            Program::Driver => Ok(Box::new(Texts(*self))),
            _ => Err(absent(program.name())),
        }
    }
}

/// What puts a run's diagnostics in order and words them, and finds the
/// programs of a test run. Each job has an
/// instance that ends with it, so it does not add to a page's memory.
struct Texts(Page);

impl Front for Texts {
    fn run(
        &mut self,
        job: Vec<u8>,
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        self.0.resident(vec![TEXTS])?.run(job, serve)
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
        serve: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<UnitColumns, String> {
        if let Some(why) = &self.failed {
            return Err(why.clone());
        }
        let answer = (self.page.job)(self.instance, &job, serve);
        taken(&answer).inspect_err(|why| self.failed = Some(why.clone()))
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
fn answered(stage: &str, given: UnitColumns) -> Result<Vec<u8>, String> {
    let [answer, rest @ ..] = given;
    if rest.iter().any(Option::is_some) {
        return Err(format!("the {stage} stage gave another column"));
    }
    answer.ok_or_else(|| format!("the {stage} stage gave no answer"))
}

/// The columns of an answer (the form of `Answers` in `compiler-host.ts`), or
/// why the stage failed.
/// cost: one pass over the answer and one copy of each column.
fn taken(answer: &[u8]) -> Result<UnitColumns, String> {
    let mut given = Ok(UnitColumns::default());
    let cut = || "the page cut a stage's answer short".to_owned();
    let (&status, mut rest) = answer.split_first().ok_or_else(cut)?;
    if status != 0 {
        return Err(String::from_utf8_lossy(rest).into_owned());
    }
    while !rest.is_empty() {
        let (tag, after) = rest.split_first_chunk::<4>().ok_or_else(cut)?;
        let (len, after) = after.split_first_chunk::<4>().ok_or_else(cut)?;
        let len = u32::from_le_bytes(*len) as usize;
        let (bytes, after) = after.split_at_checked(len).ok_or_else(cut)?;
        rest = after;
        hd_stages::columns::put(&mut given, u32::from_le_bytes(*tag), bytes);
    }
    given
}

#[cfg(test)]
mod tests {
    use super::taken;

    #[test]
    fn an_answer_the_page_cut_or_a_stage_that_failed_is_an_error() {
        let why = |answer: &[u8]| taken(answer).expect_err("an error");
        assert_eq!(why(b"\x01out of memory"), "out of memory");
        assert!(why(b"").contains("cut"));
        assert!(why(b"\0abc").contains("cut"));
        let head = |words: [u32; 2]| {
            let mut answer = vec![0];
            answer.extend(words.iter().flat_map(|w| w.to_le_bytes()));
            answer
        };
        assert!(why(&head([1, 5])).contains("cut"));
        assert!(why(&head([99, 0])).contains("tag 99"));
        assert!(taken(&[0]).is_ok());
    }
}

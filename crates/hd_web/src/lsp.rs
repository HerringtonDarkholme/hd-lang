//! The playground editor's hover and completion (issue #3265): what `hd lsp`
//! shows, over the playground's files in memory and the session's std and
//! store, inside the compiler Wasm the page already loads. The worker asks
//! through the wire's hover and completion goals ([`crate::wire`]).
//!
//! The editor's stage does the work (`selfhost/src/lsp/page.hd`), in a job
//! before and a job after the compiler's run. The page speaks no JSON-RPC: the
//! wire already carries the files and the position.
//!
//! The files are one package, analyzed as Check builds it, so a hover after a
//! Run reads the Run's checked modules from the store.

use hd_cache::MemoryStore;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Host, Packages, Reuse, StandardLibrary};
use hd_project::{MemorySources, Root};
use hd_stages::fields::{Answer, Job};

use crate::{PACKAGE, PIPELINE};

/// What the compiler's session gives a run.
#[derive(Clone, Copy)]
pub struct Compiler<'a> {
    pub std: &'a StandardLibrary,
    pub store: &'a MemoryStore,
}

/// A place in the editor: a file, a 0-based line and a UTF-16 character.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub file: &'a str,
    pub line: u32,
    pub character: u32,
}

/// A name that a completion offers.
#[derive(Debug, PartialEq, Eq)]
pub struct Offered {
    pub label: String,
    /// `local`, `item`, `method`, `field` or `module`.
    pub kind: String,
    /// A field's type.
    pub detail: Option<String>,
    /// What [`Worker::resolve`] takes, for one with documentation.
    pub key: Option<Key>,
}

/// An offered name: its completion's number, and its place in that.
pub type Key = [u32; 2];

/// The editor's side of a session.
#[derive(Default)]
pub struct Worker {
    /// What the last run decoded, for the next one.
    reuse: Reuse,
    /// How many completions there were, and the last one's run.
    completions: u32,
    completed: Option<Answered>,
}

impl Worker {
    /// What the name at `at` refers to, as Markdown (`cli.lsp.hover`), with
    /// `files` as the playground's files: `Ok(None)` at no name.
    ///
    /// Cost: one run of the checker, as one `hd lsp` hover's.
    ///
    /// # Errors
    /// The editor's stage failed.
    pub fn hover(
        &self,
        compiler: Compiler<'_>,
        files: &[(String, String)],
        at: Place<'_>,
    ) -> Result<Option<String>, String> {
        let Some(ran) = self.ask(compiler, files, at, Ask::Refers)? else {
            return Ok(None);
        };
        let mut job = Job::new("hover");
        job.bytes(&ran.answer);
        Ok(Answer::new(&answered(job, &ran)?).texts()?.pop())
    }

    /// The names that may be written at `at` (`cli.lsp.completion`), sorted by
    /// label, with `files` as the playground's files.
    ///
    /// Cost: one run of the checker, as one `hd lsp` completion's.
    ///
    /// # Errors
    /// The editor's stage failed.
    pub fn complete(
        &mut self,
        compiler: Compiler<'_>,
        files: &[(String, String)],
        at: Place<'_>,
    ) -> Result<Vec<Offered>, String> {
        self.completed = None;
        self.completions += 1;
        let Some(ran) = self.ask(compiler, files, at, Ask::Complete)? else {
            return Ok(Vec::new());
        };
        let mut job = Job::new("offers");
        job.bytes(&ran.answer);
        let answer = answered(job, &ran)?;
        self.completed = Some(ran);
        let mut place = 0;
        Answer::new(&answer).list(|a| {
            let key = [self.completions, place];
            place += 1;
            Ok(Offered {
                label: a.text()?.to_owned(),
                kind: a.text()?.to_owned(),
                detail: a.texts()?.pop(),
                key: a.flag()?.then_some(key),
            })
        })
    }

    /// The documentation of the name that the last completion offered with
    /// `key`, as Markdown: what its hover shows. `None` when another completion
    /// offered it, or its declaration is gone. Cost: one parse of the
    /// declaration's file.
    ///
    /// # Errors
    /// The editor's stage failed.
    pub fn resolve(&self, [completion, place]: Key) -> Result<Option<String>, String> {
        let last = self.completed.as_ref();
        let Some(ran) = last.filter(|_| completion == self.completions) else {
            return Ok(None);
        };
        let mut job = Job::new("document");
        job.number(place as usize);
        job.bytes(&ran.answer);
        Ok(Answer::new(&answered(job, ran)?).texts()?.pop())
    }

    /// The run that answers `ask` at a place, `Ok(None)` when its file is not
    /// among `files`.
    fn ask(
        &self,
        compiler: Compiler<'_>,
        files: &[(String, String)],
        at: Place<'_>,
        ask: Ask,
    ) -> Result<Option<Answered>, String> {
        let mut sources = MemorySources::default();
        for (path, text) in files {
            sources.insert(path, text);
        }
        let Some((_, text)) = files.iter().find(|(path, _)| path == at.file) else {
            return Ok(None);
        };
        let mut job = Job::new("place");
        job.text(text);
        job.number(at.line as usize);
        job.number(at.character as usize);
        job.flag(ask == Ask::Complete);
        let placed = crate::stage::editor(job.finish(), &mut |_| Vec::new())?;
        let mut placed = Answer::new(&placed);
        let query = Query {
            file: at.file.to_owned(),
            offset: placed.number()?,
            ask,
        };
        let packages = Packages {
            // One file outside the `src` layout builds as a single-file
            // program, as Check builds it.
            single_file: files.len() == 1 && Root::of(at.file).0 == Root::Flat,
            target: PIPELINE.0,
            level: PIPELINE.1,
            reuse: Some(&self.reuse),
            ..Packages::default()
        };
        let host = Host::serial(compiler.std, &sources, compiler.store);
        let open = [(at.file, placed.text()?)];
        Ok(Some(analyze(&host, PACKAGE, packages, &open, query)))
    }
}

/// The stage's answer to `job`, which reads the texts of `ran`.
fn answered(job: Job, ran: &Answered) -> Result<Vec<u8>, String> {
    crate::stage::editor(job.finish(), &mut |asked| {
        let mut asked = Answer::new(asked);
        let module = match asked.text() {
            Ok("text") => asked.text().ok(),
            _ => None,
        };
        let mut reply = Job::default();
        reply.maybe(module.and_then(|m| ran.file(m)).map(|(_, text)| &**text));
        reply.finish()
    })
}

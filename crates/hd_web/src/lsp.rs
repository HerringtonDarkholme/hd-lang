//! The playground editor's hover and completion (issue #3265): what `hd lsp`
//! shows, over the playground's files in memory and the session's std and
//! store, inside the compiler Wasm the page already loads. The page's stage
//! (`selfhost/src/lsp/page.hd`) maps positions and formats the JSON answers.

use hd_base::wire::{Reader, Writer};
use hd_cache::MemoryStore;
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Host, Packages, StandardLibrary};
use hd_project::{MemorySources, Root};

use crate::{PACKAGE, PIPELINE};

/// Stage opcodes matching `selfhost/src/lsp/page.hd`.
const OP_PLACE: u8 = 4;
const OP_HOVER_JSON: u8 = 5;
const OP_OFFERS_JSON: u8 = 6;
const OP_DOCUMENT_JSON: u8 = 7;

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

/// An offered name: its completion's number, and its place in that.
pub type Key = [u32; 2];

/// The editor's side of a session.
#[derive(Default)]
pub struct Worker {
    /// How many completions there were, and the last one's run.
    completions: u32,
    completed: Option<Answered>,
}

impl Worker {
    /// What the name at `at` refers to, as `{"hover":...}` JSON (`cli.lsp.hover`).
    ///
    /// # Errors
    /// The page's stage failed.
    pub fn hover(
        compiler: Compiler<'_>,
        files: &[(String, String)],
        at: Place<'_>,
    ) -> Result<String, String> {
        let placed = place(files, at, false)?;
        let placed = placed.as_ref().map(|(o, t)| (*o, t.as_str()));
        Self::hover_at(compiler, files, at.file, placed)
    }

    pub(crate) fn hover_at(
        compiler: Compiler<'_>,
        files: &[(String, String)],
        file: &str,
        placed: Option<(u32, &str)>,
    ) -> Result<String, String> {
        let Some((offset, open)) = placed else {
            return Ok("{\"hover\":null}".to_owned());
        };
        let ran = run_query(compiler, files, file, offset, open, Ask::Refers);
        let mut w = Writer::default();
        w.u8(OP_HOVER_JSON);
        w.blob(&ran.answer);
        utf8(answered(w.bytes, &ran)?)
    }

    /// The names that may be written at `at`, as `{"completion":[...]}` JSON.
    ///
    /// # Errors
    /// The page's stage failed.
    pub fn complete(
        &mut self,
        compiler: Compiler<'_>,
        files: &[(String, String)],
        at: Place<'_>,
    ) -> Result<String, String> {
        let placed = place(files, at, true)?;
        let placed = placed.as_ref().map(|(o, t)| (*o, t.as_str()));
        self.complete_at(compiler, files, at.file, placed)
    }

    pub(crate) fn complete_at(
        &mut self,
        compiler: Compiler<'_>,
        files: &[(String, String)],
        file: &str,
        placed: Option<(u32, &str)>,
    ) -> Result<String, String> {
        self.completed = None;
        self.completions += 1;
        let Some((offset, open)) = placed else {
            return Ok("{\"completion\":[]}".to_owned());
        };
        let ran = run_query(compiler, files, file, offset, open, Ask::Complete);
        let mut w = Writer::default();
        w.u8(OP_OFFERS_JSON);
        w.u32(self.completions);
        w.blob(&ran.answer);
        let json = utf8(answered(w.bytes, &ran)?)?;
        self.completed = Some(ran);
        Ok(json)
    }

    /// The documentation of the name that the last completion offered with
    /// `key`, as `{"documentation":...}` JSON.
    ///
    /// # Errors
    /// The page's stage failed.
    pub fn resolve(&self, [completion, place]: Key) -> Result<String, String> {
        let last = self.completed.as_ref();
        let Some(ran) = last.filter(|_| completion == self.completions) else {
            return Ok("{\"documentation\":null}".to_owned());
        };
        let mut w = Writer::default();
        w.u8(OP_DOCUMENT_JSON);
        w.u32(place);
        w.blob(&ran.answer);
        utf8(answered(w.bytes, ran)?)
    }
}

fn place(
    files: &[(String, String)],
    at: Place<'_>,
    complete: bool,
) -> Result<Option<(u32, String)>, String> {
    let Some((_, text)) = files.iter().find(|(path, _)| path == at.file) else {
        return Ok(None);
    };
    let mut w = Writer::default();
    w.u8(OP_PLACE);
    w.str(text);
    w.u32(at.line);
    w.u32(at.character);
    w.u8(u8::from(complete));
    let out = crate::stage::editor(w.bytes, &mut |_| Vec::new())?;
    let mut r = Reader::new(&out);
    let offset = r.u32();
    let open = r.str().to_owned();
    if !r.ok() {
        return Err("the stage's place answer is cut short".to_owned());
    }
    Ok(Some((offset, open)))
}

fn run_query(
    compiler: Compiler<'_>,
    files: &[(String, String)],
    file: &str,
    offset: u32,
    open: &str,
    ask: Ask,
) -> Answered {
    let mut sources = MemorySources::default();
    for (path, text) in files {
        sources.insert(path, text);
    }
    let packages = Packages {
        single_file: files.len() == 1 && Root::of(file).0 == Root::Flat,
        target: PIPELINE.0,
        level: PIPELINE.1,
        ..Packages::default()
    };
    let host = Host::serial(compiler.std, &sources, compiler.store);
    let query = Query {
        file: file.to_owned(),
        offset,
        ask,
    };
    analyze(&host, PACKAGE, packages, &[(file, open)], query)
}

/// The stage's answer to `job`, which reads the texts of `ran`.
fn answered(job: Vec<u8>, ran: &Answered) -> Result<Vec<u8>, String> {
    crate::stage::editor(job, &mut |asked| {
        let Some((_, text)) = std::str::from_utf8(asked).ok().and_then(|m| ran.file(m)) else {
            return vec![0];
        };
        [&[1u8], text.as_bytes()].concat()
    })
}

fn utf8(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|e| format!("the stage's answer is not UTF-8: {e}"))
}

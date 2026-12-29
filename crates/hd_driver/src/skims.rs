//! The one parse of each file of a run, which the file's skim, its module's
//! parse and each unit's build need, whichever asks first, and what Rust reads
//! of a text ([`TextFacts`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use hd_base::syntax::columns::File;
use hd_base::{NotImplemented, Stage};

use hd_base::Hash128;
use hd_base::wire::Reader;

/// What Rust reads of a module's text: what the file's skim starts with
/// (`selfhost/src/syntax/file_skim.hd`), and no stage reads, with the hash and
/// the length of the text, which follow it.
pub(crate) struct TextFacts {
    pub source_hash: Hash128,
    /// The answer to `lines M`: the text's length, and the start of each code
    /// line, a line on which a token or a documentation comment starts.
    pub code_lines: Vec<u8>,
    /// How many code lines it has, and the LF line, from 0, that each starts:
    /// what a frame's line in a `check` entry is relative to, so positions read
    /// no text.
    pub code_line_numbers: Arc<[u8]>,
    /// Whether it may declare a host trait.
    pub host_marker: bool,
    /// Whether it has a `pub` entry point.
    pub public_main: bool,
    /// The offset of each newline, in a text that may register a test case.
    pub newlines: Option<Vec<u32>>,
}

/// Those of an empty file.
impl Default for TextFacts {
    fn default() -> Self {
        TextFacts {
            source_hash: Hash128(0),
            code_lines: vec![0; 8],
            code_line_numbers: [0; 4].into(),
            host_marker: false,
            public_main: false,
            newlines: None,
        }
    }
}

impl TextFacts {
    /// How long the hash and the length of the text are.
    const HEAD: usize = 20;

    /// Those that `bytes` are, the hash and the length of the text before the
    /// rest, unless they are something else. Cost: one copy.
    pub(crate) fn read(bytes: &[u8]) -> Option<TextFacts> {
        let (head, told) = bytes.split_at_checked(Self::HEAD)?;
        Self::of(head, told)
    }

    /// Those of a skim in two ([`Self::split`]).
    pub(crate) fn of_parts(told: &[u8], rest: &[u8]) -> Option<TextFacts> {
        Self::of(rest.get(..Self::HEAD)?, told)
    }

    fn of(head: &[u8], told: &[u8]) -> Option<TextFacts> {
        let (hash, len) = head.split_at_checked(16)?;
        let mut r = Reader::new(told);
        let count = r.take(4);
        let table = 4 * Reader::new(count).u32() as usize;
        let code_lines = [len, count, r.take(table)].concat();
        let code_line_numbers = [count, r.take(table)].concat().into();
        let flags = r.u8();
        let facts = TextFacts {
            source_hash: Reader::new(hash).hash(),
            code_lines,
            code_line_numbers,
            host_marker: flags & 1 != 0,
            public_main: flags & 2 != 0,
            newlines: (flags & 4 != 0).then(|| (0..r.count()).map(|_| r.u32()).collect()),
        };
        (r.ok() && r.at_end()).then_some(facts)
    }

    /// The skim `skim` in two: what the compiler alone reads of it, and what
    /// the front stage reads, which starts with the hash and the length of the
    /// text.
    pub(crate) fn split(skim: &[u8]) -> (&[u8], &[u8]) {
        let mut r = Reader::new(skim);
        let told = r.blob();
        (told, &skim[r.pos()..])
    }
}

/// Where the one parse of a module's file is in a run ([`FileSkims::file`]).
/// The run keeps it as bytes until no job of the module's unit is left, since
/// an instance of the front stage lets go of the files that its latest jobs did
/// not read.
#[derive(Default)]
enum Parsed {
    /// No instance has parsed it.
    #[default]
    Not,
    /// An instance parses it now. It waits for nothing meanwhile.
    Running,
    /// What the stage gave, or its stop, which the module's parse reports.
    Kept(Result<Arc<File>, NotImplemented>),
}

/// A module's file: its parse.
#[derive(Default)]
struct FileParse {
    state: Mutex<Parsed>,
    /// Told when the parse is no longer `Running`.
    ended: Condvar,
}

impl FileParse {
    fn lock(&self) -> MutexGuard<'_, Parsed> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state once no instance parses the file.
    fn settled(&self) -> MutexGuard<'_, Parsed> {
        self.ended
            .wait_while(self.lock(), |parsed| matches!(parsed, Parsed::Running))
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, parsed: Parsed) {
        *self.lock() = parsed;
        self.ended.notify_all();
    }
}

/// The parse of a file that this thread's job makes. Dropping it unmade,
/// after a job that failed, lets another have it.
pub(crate) struct Parsing<'a> {
    file: &'a FileParse,
    len: u32,
    ended: bool,
}

impl Parsing<'_> {
    /// Keeps the file whose every column is `columns`, which the instance
    /// made, for the module's parse and for other instances.
    pub(crate) fn end(self, columns: &[u8]) -> Result<(), NotImplemented> {
        let file = File::of(self.len, columns.to_vec())
            .map_err(|e| NotImplemented::bug(Stage::Parse, format!("a file does not read: {e}")))?;
        self.keep(Ok(Arc::new(file)));
        Ok(())
    }

    fn keep(mut self, file: Result<Arc<File>, NotImplemented>) {
        self.ended = true;
        self.file.set(Parsed::Kept(file));
    }
}

impl Drop for Parsing<'_> {
    fn drop(&mut self) {
        if !self.ended {
            self.file.set(Parsed::Not);
        }
    }
}

/// How a unit's instance gets a file it does not hold.
pub(crate) enum Source<'a> {
    /// It parses the file, and tells the parse back where one is wanted.
    Parse(Option<Parsing<'a>>),
    /// The parse another instance made, as an answer's bytes.
    Columns(Vec<u8>),
}

/// The parses of a run's files, and the stages that make them.
pub(crate) struct FileSkims {
    /// Per module, its file's parse, which the skim makes or whatever
    /// needs it first, so a text is parsed once per run (#2625,
    /// [`FileSkims::settle`]).
    parses: Vec<FileParse>,
    /// Per module, whether a job found something in its file, which the run's
    /// report places there once every job is done.
    found: Vec<AtomicBool>,
    /// The run's ported stages, which its parses and resolutions share.
    pub(crate) stages: crate::selfhost::Session,
}

impl FileSkims {
    /// Of `modules` files, parsed in `stages`.
    pub(crate) fn new(stages: crate::selfhost::Session, modules: usize) -> Self {
        FileSkims {
            parses: (0..modules).map(|_| FileParse::default()).collect(),
            found: (0..modules).map(|_| AtomicBool::new(false)).collect(),
            stages,
        }
    }

    /// What module `m`'s file, whose text is `text`, holds. It is parsed here
    /// unless an instance has parsed it, for its skim or for a unit.
    pub(crate) fn file(
        &self,
        m: usize,
        text: &str,
        path: &str,
    ) -> Result<Arc<File>, NotImplemented> {
        loop {
            if let Parsed::Kept(file) = &*self.parses[m].settled() {
                return file.clone();
            }
            // The instance first, so that a file which is `Running` waits
            // for nothing.
            let mut instance = self.stages.hold()?;
            let Some(parsing) = self.parsing(m, text) else {
                continue;
            };
            let file = instance.file(text, path).map(Arc::new);
            parsing.keep(file.clone());
            return file;
        }
    }

    /// Claims the parse of module `m`'s file for this thread's job, unless
    /// another job has it or its parse is kept.
    fn parsing(&self, m: usize, text: &str) -> Option<Parsing<'_>> {
        let file = &self.parses[m];
        let mut state = file.lock();
        if !matches!(*state, Parsed::Not) {
            return None;
        }
        *state = Parsed::Running;
        Some(Parsing {
            file,
            len: crate::u32_of(text.len()),
            ended: false,
        })
    }

    /// How an instance whose job asks for module `m`'s file gets it.
    pub(crate) fn source(&self, m: usize, text: &str) -> Source<'_> {
        let file = &self.parses[m];
        loop {
            match &*file.settled() {
                Parsed::Kept(Ok(file)) => {
                    return Source::Columns(crate::selfhost::parsed(|out| file.write(text, out)));
                }
                Parsed::Not => {}
                // A stop ends the run.
                _ => return Source::Parse(None),
            }
            if let Some(parsing) = self.parsing(m, text) {
                return Source::Parse(Some(parsing));
            }
        }
    }

    /// Says that a job found something in module `m`'s file.
    pub(crate) fn found(&self, m: usize) {
        self.found[m].store(true, Ordering::Relaxed);
    }

    /// Lets the parse of module `m`'s file go, which no job of its unit reads
    /// again, unless the report will. A job that reads it later parses it
    /// again, such as the one that builds std's import index for the store.
    pub(crate) fn settle(&self, m: usize) {
        if self.found[m].load(Ordering::Relaxed) {
            return;
        }
        let mut state = self.parses[m].lock();
        if matches!(*state, Parsed::Kept(Ok(_))) {
            *state = Parsed::Not;
        }
    }
}

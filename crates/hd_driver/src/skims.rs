//! The one parse of each file of a run, which the file's skim, its module's
//! parse and each unit's build need, whichever asks first.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use hd_base::{NotImplemented, Stage};
use hd_syntax::columns::File;

pub use hd_syntax::FileSkim;

/// Where the one parse of a module's file is in a run whose stages keep it
/// ([`FileSkims::file`]).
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

/// A module's file: its parse, and the instance that made it.
#[derive(Default)]
struct FileParse {
    state: Mutex<(Parsed, Option<usize>)>,
    /// Told when the parse is no longer `Running`.
    ended: Condvar,
}

impl FileParse {
    fn lock(&self) -> MutexGuard<'_, (Parsed, Option<usize>)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state once no instance parses the file.
    fn settled(&self) -> MutexGuard<'_, (Parsed, Option<usize>)> {
        self.ended
            .wait_while(self.lock(), |(parsed, _)| matches!(parsed, Parsed::Running))
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, parsed: Parsed, by: Option<usize>) {
        *self.lock() = (parsed, by);
        self.ended.notify_all();
    }
}

/// The parse of a file that this thread's job makes. Dropping it unmade,
/// after a job that failed, lets another have it.
pub(crate) struct Parsing<'a> {
    file: &'a FileParse,
    len: u32,
    at: usize,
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
        self.file.set(Parsed::Kept(file), Some(self.at));
    }
}

impl Drop for Parsing<'_> {
    fn drop(&mut self) {
        if !self.ended {
            self.file.set(Parsed::Not, None);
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
    /// needs it first, so a text is parsed once per run (#2625).
    parses: Vec<FileParse>,
    /// The run's ported stages, which its parses and resolutions share.
    pub(crate) stages: crate::selfhost::Session,
}

impl FileSkims {
    /// Of `modules` files, parsed in `stages`.
    pub(crate) fn new(stages: crate::selfhost::Session, modules: usize) -> Self {
        FileSkims {
            parses: (0..modules).map(|_| FileParse::default()).collect(),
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
            if let Parsed::Kept(file) = &self.parses[m].settled().0 {
                return file.clone();
            }
            // The instance first, so that a file which is `Running` waits
            // for nothing.
            let mut instance = self.stages.hold(None, None)?;
            let Some(parsing) = self.parsing(m, text, instance.at) else {
                continue;
            };
            let file = instance.file(text, path).map(Arc::new);
            parsing.keep(file.clone());
            return file;
        }
    }

    /// Claims the parse of module `m`'s file for a job in instance `at`,
    /// unless another job has it or its parse is kept.
    fn parsing(&self, m: usize, text: &str, at: usize) -> Option<Parsing<'_>> {
        let file = &self.parses[m];
        let mut state = file.lock();
        if !matches!(state.0, Parsed::Not) {
            return None;
        }
        *state = (Parsed::Running, Some(at));
        Some(Parsing {
            file,
            len: crate::u32_of(text.len()),
            at,
            ended: false,
        })
    }

    /// Which instance parsed module `m`'s file.
    pub(crate) fn parsed_by(&self, m: usize) -> Option<usize> {
        self.parses[m].lock().1
    }

    /// How instance `at`, whose job asks for module `m`'s file, gets it.
    pub(crate) fn source(&self, m: usize, text: &str, at: usize) -> Source<'_> {
        let file = &self.parses[m];
        loop {
            match &file.settled().0 {
                Parsed::Kept(Ok(file)) => {
                    return Source::Columns(crate::selfhost::parsed(|out| file.write(text, out)));
                }
                Parsed::Not if self.stages.shares() => {}
                // One instance keeps what it parses. A stop ends the run.
                _ => return Source::Parse(None),
            }
            if let Some(parsing) = self.parsing(m, text, at) {
                return Source::Parse(Some(parsing));
            }
        }
    }
}

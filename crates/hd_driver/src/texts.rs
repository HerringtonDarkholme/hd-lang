//! Module texts, read on first use (`crates/hd_cache/DESIGN.md` §5.5). A
//! warm run takes each unchanged file's skim from its source set's
//! last-run record, so it reads the text only of a module whose checking
//! or diagnostics it needs. A text the run read is never read
//! again.

use std::sync::{Arc, OnceLock};

use hd_project::SourceSet;

/// Where one package's texts come from.
#[derive(Clone)]
pub(crate) enum TextOrigin<'a> {
    /// The set the run was given.
    Set(&'a dyn SourceSet),
    /// An owned or overlaid set registered for a sub-run (`OP_RUN_BEGIN`).
    Owned(Arc<dyn SourceSet + Send + Sync + 'a>),
    /// Nowhere, for a set that holds all its files itself.
    Gone,
}

impl TextOrigin<'_> {
    pub(crate) fn as_set(&self) -> Option<&dyn SourceSet> {
        match self {
            Self::Set(s) => Some(*s),
            Self::Owned(s) => Some(&**s),
            Self::Gone => None,
        }
    }
}

/// Per module, its text: read on first use through its package's source set.
pub(crate) struct Texts<'a> {
    cells: Box<[OnceLock<Arc<str>>]>,
    /// Per module, its package and its path in that package's set.
    sources: Vec<(u16, String)>,
    /// Per package, where its texts come from.
    from: Vec<TextOrigin<'a>>,
    /// What a set says of the first text that is not the one it listed.
    changed: OnceLock<String>,
}

/// The empty text, for a module whose text cannot be read.
fn empty() -> &'static Arc<str> {
    static EMPTY: OnceLock<Arc<str>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::from(""))
}

impl<'a> Texts<'a> {
    /// Texts read lazily through their supplied package source origins.
    pub(crate) fn lazy_origins(sources: Vec<(u16, String)>, from: Vec<TextOrigin<'a>>) -> Self {
        Texts {
            cells: sources.iter().map(|_| OnceLock::new()).collect(),
            sources,
            from,
            changed: OnceLock::new(),
        }
    }

    /// Why a text that was read is not the one that its set listed, so what
    /// was made of it has the wrong keys.
    pub(crate) fn changed(&self) -> Option<&str> {
        self.changed.get().map(String::as_str)
    }

    pub(crate) fn source_of(&self, m: usize) -> Option<(u16, &str)> {
        self.sources.get(m).map(|(p, s)| (*p, s.as_str()))
    }

    /// Module `m`'s text, read now if it was not; `None` past the end or
    /// of a set that is not there.
    pub(crate) fn get(&self, m: usize) -> Option<&Arc<str>> {
        let cell = self.cells.get(m)?;
        if let Some(t) = cell.get() {
            return Some(t);
        }
        let (package, path) = &self.sources[m];
        let read = |set: &dyn SourceSet| {
            let text = set.text(path).unwrap_or_else(|| Arc::clone(empty()));
            if set.has_read_errors()
                && let Some(why) = set.read_error()
            {
                let _ = self.changed.set(why);
            }
            text
        };
        let text = read(self.from.get(usize::from(*package))?.as_set()?);
        Some(cell.get_or_init(|| text))
    }
}

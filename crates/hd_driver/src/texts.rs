//! Module texts, read on first use (`crates/hd_cache/DESIGN.md` §5.5). A
//! warm run takes each unchanged file's skim from its source set's
//! last-run record, so it reads the text only of a module whose checking
//! or diagnostics it needs. The output keeps the same cells: a text the
//! run read is never read again, and one it did not read is read when a
//! caller (a diagnostic's position, a panic's line) asks for it.

use std::sync::{Arc, OnceLock};

use hd_base::lines::LineIndex;
use hd_project::SourceSet;

/// Where one package's texts come from.
#[derive(Clone)]
enum Origin<'a> {
    /// The set the run was given.
    Set(&'a dyn SourceSet),
    /// A handle that outlives the run (`SourceSet::detach`).
    Detached(Arc<dyn SourceSet + Send>),
    /// None: the text of a module the run did not read is unknown.
    Gone,
}

/// Per module, its text: read on first use through its package's source
/// set, or given up front.
#[derive(Clone)]
pub struct Texts<'a> {
    cells: Arc<[OnceLock<Arc<str>>]>,
    /// Per module, its text's line index, built on first use.
    lines: Arc<[OnceLock<LineIndex>]>,
    /// Per module, its package and its path in that package's set.
    sources: Arc<[(u16, String)]>,
    /// Per package, where its texts come from.
    from: Arc<[Origin<'a>]>,
}

/// The empty text, for a module whose text cannot be read.
pub(crate) fn empty() -> &'static Arc<str> {
    static EMPTY: OnceLock<Arc<str>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::from(""))
}

impl<'a> Texts<'a> {
    /// Texts read lazily through their supplied package source sets.
    pub(crate) fn lazy(sources: &[(u16, String)], sets: &[&'a dyn SourceSet]) -> Self {
        let from = sets.iter().map(|s| Origin::Set(*s)).collect();
        Texts {
            cells: sources.iter().map(|_| OnceLock::new()).collect(),
            lines: sources.iter().map(|_| OnceLock::new()).collect(),
            sources: sources.into(),
            from,
        }
    }

    /// Texts given up front, one per module.
    #[cfg(feature = "testing")]
    pub(crate) fn ready(texts: Vec<Arc<str>>) -> Self {
        let sources: Arc<[(u16, String)]> = texts.iter().map(|_| (0, String::new())).collect();
        Texts {
            lines: texts.iter().map(|_| OnceLock::new()).collect(),
            cells: texts.into_iter().map(OnceLock::from).collect(),
            sources,
            from: Arc::new([Origin::Gone]),
        }
    }

    /// The text of each module of `places`, if it was read.
    pub(crate) fn read_at(&self, places: &[usize]) -> Vec<Option<Arc<str>>> {
        places
            .iter()
            .map(|&m| self.cells[m].get().cloned())
            .collect()
    }

    /// Per module, its text if it was read.
    pub(crate) fn read(&self) -> Vec<Option<Arc<str>>> {
        self.cells.iter().map(|c| c.get().cloned()).collect()
    }

    /// These texts, with those `read` holds already read.
    pub(crate) fn with_read(self, read: Vec<Option<Arc<str>>>) -> Self {
        for (cell, text) in self.cells.iter().zip(read) {
            if let Some(text) = text {
                let _ = cell.set(text);
            }
        }
        self
    }

    /// The same cells, readable after the run: each package's set is
    /// detached, or its unread texts are gone.
    pub(crate) fn detach(&self) -> Texts<'static> {
        let from = self
            .from
            .iter()
            .map(|f| match f {
                Origin::Set(s) => s.detach().map_or(Origin::Gone, Origin::Detached),
                Origin::Detached(s) => Origin::Detached(Arc::clone(s)),
                Origin::Gone => Origin::Gone,
            })
            .collect();
        Texts {
            cells: Arc::clone(&self.cells),
            lines: Arc::clone(&self.lines),
            sources: Arc::clone(&self.sources),
            from,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Module `m`'s text, read now if it was not; `None` past the end or
    /// when its set is gone and the run never read it.
    #[must_use]
    pub fn get(&self, m: usize) -> Option<&Arc<str>> {
        let cell = self.cells.get(m)?;
        if let Some(t) = cell.get() {
            return Some(t);
        }
        let (package, path) = &self.sources[m];
        let read = |set: &dyn SourceSet| set.text(path).unwrap_or_else(|| Arc::clone(empty()));
        let text = match self.from.get(usize::from(*package))? {
            Origin::Set(s) => read(*s),
            Origin::Detached(s) => read(&**s),
            Origin::Gone => return None,
        };
        Some(cell.get_or_init(|| text))
    }
}

impl Texts<'_> {
    /// The 1-based line and column of byte `offset` in module `m`'s text
    /// (`None` as for [`Self::get`]). The column counts characters after
    /// the line's last newline. The text's line index is built on the
    /// first call, so locating d positions in a text of n bytes costs
    /// n + d log n.
    #[must_use]
    pub fn line_column(&self, m: usize, offset: usize) -> Option<(usize, usize)> {
        let text = self.get(m)?;
        let lines = self.lines[m].get_or_init(|| LineIndex::new(text.as_bytes()));
        Some(lines.line_column(offset.min(text.len())))
    }
}

impl std::ops::Index<usize> for Texts<'_> {
    type Output = Arc<str>;
    /// Module `m`'s text, read now if it was not; empty when it cannot be.
    fn index(&self, m: usize) -> &Arc<str> {
        self.get(m).unwrap_or_else(|| empty())
    }
}

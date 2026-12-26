//! Unsaved editor text over a package's sources, as gopls lays its
//! overlays over the file system: an open document's text replaces the
//! file of its path, or adds it when no file has that path, and every
//! other file reads through to the base set. The driver needs nothing
//! new: an overlaid file is listed with its content's stamp, as
//! `DiskSources::set_text` lists a text `hd check --fix` tries, so the
//! base set's last-run record and the cache keys see an edited file as
//! changed and every other file as it was.
//!
//! Cost: a listing is a merge of the base listing with the overlaid paths,
//! linear in both; a read is one map probe before the base read.

use std::collections::BTreeMap;
use std::sync::Arc;

use hd_base::Hash128;
use hd_project::{SourceEntry, SourceSet, content_stamp};
use hd_syntax::FileSkim;

type Files = BTreeMap<String, (Arc<[u8]>, Hash128)>;

/// A base source set with some files' text replaced.
pub struct Overlay<'a> {
    base: &'a dyn SourceSet,
    files: Arc<Files>,
}

impl<'a> Overlay<'a> {
    /// `base` read with each `(path, text)` of `texts` in place of its file.
    pub fn new<'t>(
        base: &'a dyn SourceSet,
        texts: impl IntoIterator<Item = (&'t str, &'t str)>,
    ) -> Self {
        let files = texts
            .into_iter()
            .map(|(path, text)| {
                let bytes: Arc<[u8]> = Arc::from(text.as_bytes());
                (path.to_owned(), (bytes, content_stamp(text.as_bytes())))
            })
            .collect();
        Overlay {
            base,
            files: Arc::new(files),
        }
    }
}

fn merged(base: Vec<SourceEntry>, files: &Files) -> Vec<SourceEntry> {
    let entry = |(path, (bytes, stamp)): (&String, &(Arc<[u8]>, Hash128))| SourceEntry {
        path: path.clone(),
        size: bytes.len() as u64,
        stamp: Some(*stamp),
    };
    let mut out = Vec::with_capacity(base.len() + files.len());
    let mut over = files.iter().peekable();
    for e in base {
        while let Some((path, _)) = over.peek() {
            if path.as_bytes() < e.path.as_bytes() {
                out.extend(over.next().map(entry));
            } else {
                break;
            }
        }
        if over.peek().is_some_and(|(path, _)| **path == e.path) {
            out.extend(over.next().map(entry));
        } else {
            out.push(e);
        }
    }
    out.extend(over.map(entry));
    out
}

impl SourceSet for Overlay<'_> {
    fn has_read_errors(&self) -> bool {
        self.base.has_read_errors()
    }
    fn read_error(&self) -> Option<String> {
        self.base.read_error()
    }
    fn list(&self) -> Vec<SourceEntry> {
        merged(self.base.list(), &self.files)
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        match self.files.get(path) {
            Some((bytes, _)) => Some(Arc::clone(bytes)),
            None => self.base.read(path),
        }
    }
    fn precomputed_skim(&self, path: &str) -> Option<Arc<FileSkim>> {
        if self.files.contains_key(path) {
            None
        } else {
            self.base.precomputed_skim(path)
        }
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        match self.files.get(path) {
            Some((bytes, _)) => Some(Arc::from(String::from_utf8_lossy(bytes).as_ref())),
            None => self.base.text(path),
        }
    }
    fn identity(&self) -> Option<Hash128> {
        self.base.identity()
    }
    fn partial(&self) -> bool {
        self.base.partial()
    }
    fn metadata_stamps(&self) -> bool {
        self.base.metadata_stamps()
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(Detached {
            base: self.base.detach()?,
            files: Arc::clone(&self.files),
        }))
    }
}

/// An overlay that reads after the run.
struct Detached {
    base: Arc<dyn SourceSet + Send>,
    files: Arc<Files>,
}

impl SourceSet for Detached {
    fn list(&self) -> Vec<SourceEntry> {
        merged(self.base.list(), &self.files)
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        match self.files.get(path) {
            Some((bytes, _)) => Some(Arc::clone(bytes)),
            None => self.base.read(path),
        }
    }
    fn identity(&self) -> Option<Hash128> {
        self.base.identity()
    }
    fn partial(&self) -> bool {
        self.base.partial()
    }
    fn metadata_stamps(&self) -> bool {
        self.base.metadata_stamps()
    }
}

#[cfg(test)]
mod tests {
    use super::Overlay;
    use hd_project::{MemorySources, SourceSet};

    #[test]
    fn an_overlay_replaces_and_adds_files_in_path_order() {
        let mut base = MemorySources::named("p");
        base.insert("src/a.hd", "a");
        base.insert("src/c.hd", "c");
        let o = Overlay::new(
            &base,
            [("src/c.hd", "C!"), ("src/b.hd", "b"), ("src/d.hd", "d")],
        );
        let listed: Vec<_> = o.list().into_iter().map(|e| (e.path, e.size)).collect();
        assert_eq!(
            listed,
            [
                ("src/a.hd".to_owned(), 1),
                ("src/b.hd".to_owned(), 1),
                ("src/c.hd".to_owned(), 2),
                ("src/d.hd".to_owned(), 1)
            ]
        );
        assert_eq!(o.read("src/c.hd").as_deref(), Some(&b"C!"[..]));
        assert_eq!(o.read("src/a.hd").as_deref(), Some(&b"a"[..]));
        assert_eq!(o.identity(), base.identity());
        let after = o.detach().expect("detach");
        assert_eq!(after.read("src/b.hd").as_deref(), Some(&b"b"[..]));
    }
}

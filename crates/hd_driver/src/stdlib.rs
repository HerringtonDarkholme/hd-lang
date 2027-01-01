//! Host-supplied std: native files, plus generated entry glue. No filesystem, download, source embedding or runtime content hashes.

use hd_base::Hash128;
use hd_project::{SourceEntry, SourceSet};
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
pub struct StandardLibrary {
    source: Arc<dyn SourceSet + Send>,
    pub hash: Hash128,
}

impl StandardLibrary {
    #[must_use]
    pub fn new(source: Arc<dyn SourceSet + Send>, hash: Hash128) -> Self {
        Self { source, hash }
    }
}

impl SourceSet for StandardLibrary {
    fn has_read_errors(&self) -> bool {
        self.source.has_read_errors()
    }

    fn read_error(&self) -> Option<String> {
        self.source.read_error()
    }
    fn list(&self) -> Vec<SourceEntry> {
        let mut files = self.source.list();
        let entry = SourceEntry {
            path: crate::ENTRY_PATH.to_owned(),
            stamp: crate::STD_ENTRY_STAMP,
        };
        match files.binary_search_by(|file| file.path.as_str().cmp(crate::ENTRY_PATH)) {
            Ok(index) => files[index] = entry,
            Err(index) => files.insert(index, entry),
        }
        files
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        if path == crate::ENTRY_PATH {
            Some(Arc::from(crate::RT_SOURCE.as_bytes()))
        } else {
            self.source.read(path)
        }
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        if path == crate::ENTRY_PATH {
            static ENTRY: OnceLock<Arc<str>> = OnceLock::new();
            Some(Arc::clone(
                ENTRY.get_or_init(|| Arc::from(crate::RT_SOURCE)),
            ))
        } else {
            self.source.text(path)
        }
    }
    fn identity(&self) -> Option<Hash128> {
        self.source.identity()
    }
    fn precomputed_skim(&self, path: &str) -> Option<&[u8]> {
        if path == crate::ENTRY_PATH {
            Some(include_bytes!(concat!(env!("OUT_DIR"), "/rt_entry.skim")))
        } else {
            self.source.precomputed_skim(path)
        }
    }
}

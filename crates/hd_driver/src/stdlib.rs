//! Host-supplied std: native files or a browser bundle, plus generated entry
//! glue. No filesystem, download, source embedding or runtime content hashes.

use hd_base::Hash128;
use hd_project::{SourceEntry, SourceSet};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
pub struct StandardLibrary {
    source: Arc<dyn SourceSet + Send>,
    import_index: Arc<OnceLock<hd_resolve::iface::ImportIndex>>,
    pub hash: Hash128,
}

impl StandardLibrary {
    #[must_use]
    pub fn new(source: Arc<dyn SourceSet + Send>, hash: Hash128) -> Self {
        Self {
            source,
            hash,
            import_index: Arc::new(OnceLock::new()),
        }
    }

    /// cost: O(B+P+F log F) to validate/copy text and build the ordered index;
    /// O(log F) lookup thereafter, for text bytes B, path bytes P and files F.
    pub fn from_bundle(bytes: &[u8], expected: Hash128) -> Result<Self, String> {
        let bundle = hd_project::std_bundle::decode(bytes).map_err(str::to_owned)?;
        if bundle.hash != expected {
            return Err("std bundle does not match this compiler".to_owned());
        }
        let files = bundle
            .files
            .into_iter()
            .zip(bundle.stamps)
            .map(|((path, text), stamp)| (path.to_owned(), (Arc::<str>::from(text), stamp)))
            .collect();
        Ok(Self::new(
            Arc::new(BundleSources {
                files,
                hash: bundle.hash,
            }),
            bundle.hash,
        ))
    }
}

impl StandardLibrary {
    /// Its import index, made by `build` for the first run that needs it.
    pub(crate) fn import_index(
        &self,
        build: impl FnOnce() -> hd_resolve::iface::ImportIndex,
    ) -> &hd_resolve::iface::ImportIndex {
        self.import_index.get_or_init(build)
    }

    /// The index, if a run made it. It never waits for one being made.
    pub(crate) fn held_import_index(&self) -> Option<&hd_resolve::iface::ImportIndex> {
        self.import_index.get()
    }
}

#[derive(Clone)]
struct BundleSources {
    files: BTreeMap<String, (Arc<str>, Hash128)>,
    hash: Hash128,
}

impl SourceSet for BundleSources {
    fn list(&self) -> Vec<SourceEntry> {
        self.files
            .iter()
            .map(|(path, (text, stamp))| SourceEntry {
                path: path.clone(),
                size: text.len() as u64,
                stamp: Some(*stamp),
            })
            .collect()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.text(path).map(|text| Arc::from(text.as_bytes()))
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        self.files.get(path).map(|(text, _)| Arc::clone(text))
    }
    fn identity(&self) -> Option<Hash128> {
        Some(self.hash)
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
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
            size: crate::RT_SOURCE.len() as u64,
            stamp: Some(crate::STD_ENTRY_STAMP),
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
    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_project::file_skim::FileSkim>> {
        if path == crate::ENTRY_PATH {
            static ENTRY: OnceLock<Option<Arc<hd_project::file_skim::FileSkim>>> = OnceLock::new();
            // build.rs decoded these bytes. Without a skim the syntax stage
            // reads the text, as it does any other file's.
            let skim = include_bytes!(concat!(env!("OUT_DIR"), "/rt_entry.skim"));
            let decoded = || hd_project::std_bundle::decode_skim(skim).ok().map(Arc::new);
            ENTRY.get_or_init(decoded).clone()
        } else {
            self.source.precomputed_skim(path)
        }
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
    }
}

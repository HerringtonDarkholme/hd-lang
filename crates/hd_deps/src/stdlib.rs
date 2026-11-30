//! Installed std sources: one manifest read, then only requested source files.
//! The distributor supplies hashes; loading never hashes or walks the tree.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::Hash128;
use hd_project::{SourceEntry, SourceSet};

pub const MANIFEST: &str = "hd-std.manifest";

struct File {
    entry: SourceEntry,
    skim: Arc<hd_project::file_skim::FileSkim>,
    text: OnceLock<Result<Arc<str>, String>>,
}

struct Inner {
    root: PathBuf,
    files: Vec<File>,
    errors: Mutex<Vec<String>>,
}

#[derive(Clone)]
pub struct StdSources(Arc<Inner>);

impl StdSources {
    /// Reads a build-generated manifest. Its identity must match the compiler;
    /// installation verifies the archive containing the manifest and files.
    /// cost: O(manifest bytes + path bytes + file count), no source reads.
    pub fn open(root: &Path, manifest: &Path, expected: Hash128) -> Result<Self, String> {
        if !root.is_dir() {
            return Err(format!(
                "std source directory {} is missing; install a complete hd release or set HD_STD",
                root.display()
            ));
        }
        let bytes = std::fs::read(manifest).map_err(|error| {
            format!(
                "cannot read std manifest {}: {error}; install a complete hd release or set HD_STD",
                manifest.display()
            )
        })?;
        let decoded = hd_project::std_bundle::decode_manifest(&bytes)
            .map_err(|error| format!("invalid std manifest {}: {error}", manifest.display()))?;
        if decoded.hash != expected {
            return Err(format!(
                "std manifest {} does not match this compiler (expected {:032x}, found {:032x}); install its matching std source tree",
                manifest.display(),
                expected.0,
                decoded.hash.0
            ));
        }
        let files = decoded
            .files
            .into_iter()
            .map(|file| File {
                skim: file.metadata,
                entry: SourceEntry {
                    path: file.path.to_owned(),
                    size: file.size,
                    stamp: Some(file.stamp),
                },
                text: OnceLock::new(),
            })
            .collect();
        Ok(Self(Arc::new(Inner {
            root: root.to_owned(),
            files,
            errors: Mutex::new(Vec::new()),
        })))
    }

    /// Failed reads are retained once, so a CLI can report the installation
    /// failure rather than treating an unreadable dependency as an empty file.
    pub fn errors(&self) -> Vec<String> {
        self.0
            .errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl SourceSet for StdSources {
    fn list(&self) -> Vec<SourceEntry> {
        self.0.files.iter().map(|file| file.entry.clone()).collect()
    }

    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.text(path).map(|text| Arc::from(text.as_bytes()))
    }

    fn text(&self, path: &str) -> Option<Arc<str>> {
        let index = self
            .0
            .files
            .binary_search_by(|file| file.entry.path.as_str().cmp(path))
            .ok()?;
        let file = &self.0.files[index];
        // cost: one O(log F) indexed lookup; a file's B bytes read/validated
        // once per process. No directory scan, content hash or repeated copy.
        file.text.get_or_init(|| {
            let full = self.0.root.join(path);
            let result = std::fs::read_to_string(&full).map_err(|error| format!("cannot read std source {}: {error}", full.display())).and_then(|text| {
                if text.len() as u64 != file.entry.size {
                    return Err(format!("std source {} does not match its manifest; rebuild or reinstall the std source tree", full.display()));
                }
                Ok(Arc::from(text))
            });
            if let Err(error) = &result {
                self.0.errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(error.clone());
            }
            result
        }).as_ref().ok().cloned()
    }

    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_project::file_skim::FileSkim>> {
        let index = self
            .0
            .files
            .binary_search_by(|file| file.entry.path.as_str().cmp(path))
            .ok()?;
        Some(Arc::clone(&self.0.files[index].skim))
    }

    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/1558")
                .join(format!(
                    "std-files-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            std::fs::create_dir_all(&root).expect("fixture directory");
            Self(root)
        }
        fn manifest(&self) -> Hash128 {
            let bytes = hd_project::std_bundle::encode_manifest(&[
                ("a.hd", "contents"),
                ("b.hd", "missing"),
            ])
            .expect("encode manifest");
            let hash = hd_project::std_bundle::decode_manifest(&bytes)
                .expect("decode manifest")
                .hash;
            std::fs::write(self.0.join(MANIFEST), bytes).expect("manifest file");
            hash
        }
        fn open(&self, hash: Hash128) -> Result<StdSources, String> {
            StdSources::open(&self.0, &self.0.join(MANIFEST), hash)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn native_manifest_is_lazy_and_each_text_or_error_is_cached_once() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        std::fs::write(fixture.0.join("a.hd"), "contents").expect("source file");
        let sources = fixture
            .open(hash)
            .expect("manifest alone opens; b.hd is not needed");
        assert_eq!(sources.list().len(), 2);
        assert!(sources.errors().is_empty());
        let text = sources.text("a.hd").expect("a.hd");
        std::fs::remove_file(fixture.0.join("a.hd")).expect("remove after first read");
        assert!(Arc::ptr_eq(
            &text,
            &sources.text("a.hd").expect("cached a.hd")
        ));
        assert!(sources.text("b.hd").is_none());
        assert!(sources.text("b.hd").is_none());
        assert_eq!(sources.errors().len(), 1);
        assert!(sources.errors()[0].contains("b.hd"));
    }

    #[test]
    fn wrong_identity_and_changed_file_size_are_actionable_errors() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        let wrong = fixture.open(Hash128(hash.0 ^ 1));
        assert!(matches!(wrong, Err(message) if message.contains("does not match this compiler")));
        let sources = fixture.open(hash).expect("matching identity");
        std::fs::write(fixture.0.join("a.hd"), "different length").expect("changed source");
        assert!(sources.text("a.hd").is_none());
        assert!(sources.errors()[0].contains("does not match its manifest"));
    }
}

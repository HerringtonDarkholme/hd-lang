//! Installed std sources: one manifest read, then only requested source files
//! and skims. Files std's documentation includes are manifest entries too,
//! read and verified the same way, but they are no sources: [`SourceSet::list`]
//! leaves them out (`cli.doc.include.std`).
//! The distributor supplies hashes; opening never walks or hashes the tree.
//! Each requested file is verified once before its bytes can back cached facts.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::Hash128;
use hd_project::file_skim::FileSkim;
use hd_project::std_bundle::{Kind, kind_of};
use hd_project::{SourceEntry, SourceSet};

pub const MANIFEST: &str = "hd-std.manifest";

struct File {
    entry: SourceEntry,
    /// The file's skim bytes in [`Inner::manifest`]; empty for an included
    /// document, which has no skim.
    skim_bytes: Range<usize>,
    /// The decoded skim, once a check asks for it; `None` when its bytes
    /// do not decode, which is reported as an installation error.
    skim: OnceLock<Option<Arc<FileSkim>>>,
    text: OnceLock<Result<Arc<str>, String>>,
}

struct Inner {
    root: PathBuf,
    /// The manifest file, named by a skim that does not decode.
    manifest_path: PathBuf,
    /// The manifest's bytes, kept so each skim is decoded on first use:
    /// a warm check uses none of them (#3214).
    manifest: Vec<u8>,
    files: Vec<File>,
    errors: Mutex<Vec<String>>,
    failed: AtomicBool,
    reported: AtomicBool,
}

#[derive(Clone)]
pub struct StdSources(Arc<Inner>);

impl StdSources {
    /// Reads a build-generated manifest. Its identity must match the compiler;
    /// installation verifies the archive containing the manifest and files.
    /// `version` is the compiler's release version, which a mismatch names
    /// beside the manifest's (`cli.command.std-version`). `remedy` tells the
    /// user how a missing installation is repaired.
    /// cost: O(manifest bytes + path bytes + file count), no source reads
    /// and no skim decoded.
    pub fn open(
        root: &Path,
        manifest: &Path,
        expected: Hash128,
        version: &str,
        remedy: &str,
    ) -> Result<Self, String> {
        if !root.is_dir() {
            return Err(format!(
                "std source directory {} is missing; {remedy}",
                root.display()
            ));
        }
        let bytes = std::fs::read(manifest).map_err(|error| {
            format!(
                "cannot read std manifest {}: {error}; {remedy}",
                manifest.display()
            )
        })?;
        // The header alone names a mismatch, even in a format this compiler
        // cannot decode further; a matching identity has this format.
        if let Some((found, built_by)) = hd_project::std_bundle::manifest_identity(&bytes)
            && found != expected
        {
            let built_by = built_by.map_or_else(
                || "an older hd".to_owned(),
                |built_by| format!("hd {built_by}"),
            );
            return Err(format!(
                "the std tree {} is from {built_by}, and this compiler is hd {version} \
                 (std identity {:032x}, expected {:032x}); \
                 reinstall the release, or rebuild `hd_command` and repackage std",
                root.display(),
                found.0,
                expected.0
            ));
        }
        let decoded = hd_project::std_bundle::decode_manifest(&bytes)
            .map_err(|error| format!("invalid std manifest {}: {error}", manifest.display()))?;
        let files = decoded
            .files
            .into_iter()
            .map(|file| File {
                skim_bytes: file.metadata,
                skim: OnceLock::new(),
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
            manifest_path: manifest.to_owned(),
            manifest: bytes,
            files,
            errors: Mutex::new(Vec::new()),
            failed: AtomicBool::new(false),
            reported: AtomicBool::new(false),
        })))
    }

    /// The directory the std sources are read from.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.0.root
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

    /// Last-chance native CLI reporting, when no driver diagnostic consumed
    /// the failed load. The underlying failure remains available to every run.
    #[must_use]
    pub fn unreported_errors(&self) -> Vec<String> {
        if self.0.reported.load(Ordering::Relaxed) {
            Vec::new()
        } else {
            self.errors()
        }
    }

    /// Whether a requested file could not attest the manifest's input identity.
    /// Monotone within this immutable source set; cache publication needs only
    /// this atomic read, not a lock or a copy of the diagnostic strings.
    #[must_use]
    pub fn has_read_errors(&self) -> bool {
        self.0.failed.load(Ordering::Acquire)
    }
}

impl SourceSet for StdSources {
    fn has_read_errors(&self) -> bool {
        self.has_read_errors()
    }

    fn read_error(&self) -> Option<String> {
        let error = self
            .0
            .errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .first()
            .cloned();
        if error.is_some() {
            self.0.reported.store(true, Ordering::Relaxed);
        }
        error
    }

    fn list(&self) -> Vec<SourceEntry> {
        self.0
            .files
            .iter()
            .filter(|file| kind_of(&file.skim_bytes) == Kind::Source)
            .map(|file| file.entry.clone())
            .collect()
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
        // cost: one O(log F) indexed lookup; a requested file's B bytes are
        // read, hashed and validated once per process. Unrequested files and
        // warm cache hits require no source read or hash.
        file.text.get_or_init(|| {
            let full = self.0.root.join(path);
            let result = std::fs::read_to_string(&full).map_err(|error| format!("cannot read std source {}: {error}", full.display())).and_then(|text| {
                let found = hd_project::content_stamp(text.as_bytes());
                if text.len() as u64 != file.entry.size
                    || file.entry.stamp != Some(found)
                {
                    let expected = file.entry.stamp.map_or_else(|| "missing".to_owned(), |h| format!("{:032x}", h.0));
                    return Err(format!("std module {path} ({}) does not match its manifest: expected digest {expected}, found digest {:032x}; reinstall the release, or rebuild `hd_command` and repackage std", full.display(), found.0));
                }
                Ok(Arc::from(text))
            });
            if let Err(error) = &result {
                self.0.errors.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(error.clone());
                // Publish the message before another worker observes the flag.
                self.0.failed.store(true, Ordering::Release);
            }
            result
        }).as_ref().ok().cloned()
    }

    fn precomputed_skim(&self, path: &str) -> Option<Arc<FileSkim>> {
        let index = self
            .0
            .files
            .binary_search_by(|file| file.entry.path.as_str().cmp(path))
            .ok()?;
        let file = &self.0.files[index];
        if kind_of(&file.skim_bytes) == Kind::Document {
            return None;
        }
        // cost: one O(log F) lookup; a requested file's skim is decoded
        // once per process, and an unrequested one never.
        file.skim
            .get_or_init(|| {
                match hd_project::std_bundle::decode_skim(&self.0.manifest[file.skim_bytes.clone()]) {
                    Ok(skim) => Some(Arc::new(skim)),
                    Err(error) => {
                        self.0
                            .errors
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(format!(
                                "invalid std manifest {}: {error} of {path}; reinstall the release, or rebuild `hd_command` and repackage std",
                                self.0.manifest_path.display()
                            ));
                        // Publish the message before another worker observes the flag.
                        self.0.failed.store(true, Ordering::Release);
                        None
                    }
                }
            })
            .clone()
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
            let [a, b] = ["contents", "missing"].map(hd_testkit::file_skim);
            let bytes = hd_project::std_bundle::encode_manifest(
                &[
                    ("a.hd", "contents", Some(&a)),
                    ("b.hd", "missing", Some(&b)),
                    ("guide.md", "A guide.", None),
                ],
                "0.0.1",
            )
            .expect("encode manifest");
            let hash = hd_project::std_bundle::decode_manifest(&bytes)
                .expect("decode manifest")
                .hash;
            std::fs::write(self.0.join(MANIFEST), bytes).expect("manifest file");
            hash
        }
        fn open(&self, hash: Hash128) -> Result<StdSources, String> {
            StdSources::open(&self.0, &self.0.join(MANIFEST), hash, "0.0.2", "reinstall")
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
        assert!(!sources.has_read_errors());
        let text = sources.text("a.hd").expect("a.hd");
        std::fs::remove_file(fixture.0.join("a.hd")).expect("remove after first read");
        assert!(Arc::ptr_eq(
            &text,
            &sources.text("a.hd").expect("cached a.hd")
        ));
        assert!(sources.text("b.hd").is_none());
        assert!(sources.text("b.hd").is_none());
        assert_eq!(sources.errors().len(), 1);
        assert!(sources.has_read_errors());
        assert!(sources.errors()[0].contains("b.hd"));
    }

    /// An included document is no source: it is not listed and has no
    /// skim, but it is read once and verified as a source is.
    #[test]
    fn an_included_document_is_read_and_verified_like_a_source_but_not_listed() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        let sources = fixture.open(hash).expect("manifest opens");
        assert!(sources.list().iter().all(|e| e.path != "guide.md"));
        assert!(sources.precomputed_skim("guide.md").is_none());
        assert!(sources.errors().is_empty(), "no skim is no error");
        std::fs::write(fixture.0.join("guide.md"), "A guide!").expect("document");
        assert!(sources.text("guide.md").is_none());
        assert!(sources.errors()[0].contains("guide.md"));
        let fresh = fixture.open(hash).expect("manifest opens");
        std::fs::write(fixture.0.join("guide.md"), "A guide.").expect("document");
        assert_eq!(fresh.text("guide.md").as_deref(), Some("A guide."));
    }

    /// A skim is decoded on its first request and kept; one that does not
    /// decode is an installation error, and the check lexes the source.
    #[test]
    fn each_skim_is_decoded_on_first_request_and_a_bad_one_is_reported() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        let sources = fixture.open(hash).expect("manifest opens");
        assert!(sources.0.files.iter().all(|file| file.skim.get().is_none()));
        let skim = sources.precomputed_skim("a.hd").expect("a.hd skim");
        assert_eq!(*skim, hd_testkit::file_skim("contents"));
        assert!(Arc::ptr_eq(
            &skim,
            &sources.precomputed_skim("a.hd").expect("kept a.hd skim")
        ));
        assert!(sources.0.files[1].skim.get().is_none());
        assert!(sources.precomputed_skim("c.hd").is_none());
        assert!(!sources.has_read_errors());

        let mut bytes = std::fs::read(fixture.0.join(MANIFEST)).expect("manifest bytes");
        let manifest = hd_project::std_bundle::decode_manifest(&bytes).expect("framing");
        let range = manifest.files[1].metadata.clone();
        bytes[range].fill(0xff);
        std::fs::write(fixture.0.join(MANIFEST), bytes).expect("corrupt skim");
        let sources = fixture.open(hash).expect("framing still opens");
        assert!(sources.precomputed_skim("a.hd").is_some());
        assert!(!sources.has_read_errors());
        assert!(sources.precomputed_skim("b.hd").is_none());
        assert!(sources.has_read_errors());
        assert!(sources.errors()[0].contains("invalid std file metadata of b.hd"));
    }

    #[test]
    fn wrong_identity_and_changed_file_size_are_actionable_errors() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        let wrong = fixture.open(Hash128(hash.0 ^ 1));
        assert!(
            matches!(&wrong, Err(message) if message.contains("is from hd 0.0.1, and this compiler is hd 0.0.2")),
            "{:?}",
            wrong.err()
        );
        let sources = fixture.open(hash).expect("matching identity");
        std::fs::write(fixture.0.join("a.hd"), "different length").expect("changed source");
        assert!(sources.text("a.hd").is_none());
        assert!(sources.errors()[0].contains("does not match its manifest"));
    }

    #[test]
    fn same_length_content_must_attest_its_declared_stamp() {
        let fixture = Fixture::new();
        let hash = fixture.manifest();
        std::fs::write(fixture.0.join("a.hd"), "CONTENTS").expect("same-sized changed source");
        let sources = fixture.open(hash).expect("matching manifest identity");
        assert!(!sources.has_read_errors());
        assert!(sources.text("a.hd").is_none());
        assert!(sources.has_read_errors());
        assert!(sources.errors()[0].contains("does not match its manifest"));
        let error = sources.read_error().expect("failed source load");
        assert!(error.contains(&format!(
            "expected digest {:032x}",
            hd_project::content_stamp(b"contents").0
        )));
        assert!(error.contains(&format!(
            "found digest {:032x}",
            hd_project::content_stamp(b"CONTENTS").0
        )));
        assert!(
            sources.unreported_errors().is_empty(),
            "the driver owns reporting now"
        );
        assert_eq!(
            sources.read_error().as_deref(),
            Some(error.as_str()),
            "future builds retain the same failure"
        );
        assert!(sources.text("a.hd").is_none());
        assert_eq!(sources.errors().len(), 1, "a failed read is retained once");
    }
}

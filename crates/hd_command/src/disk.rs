//! The disk `SourceSet` and thin set registration for `DriverHost`.
//! The program `hd` discovers packages, dependencies, manifests, and content
//! hashes (`selfhost/src/deps/program.hd`) and registers only each file set's
//! directory and file listing here; Rust reads file bytes lazily on demand and
//! detects mid-command disk modifications.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hd_base::{Hash128, HashMap, HashSet, SliceSort as _, StableHasher};
use hd_project::{SourceEntry, SourceSet, content_stamp};

/// This toolchain's version, which a manifest's `[package] hd` minimum is
/// compared with (`module.toolchain.graph-minimum`).
pub(crate) const TOOLCHAIN: &str = env!("CARGO_PKG_VERSION");

/// The `.hd` files under a root, read on demand. Discovery knows the
/// source root as `src`; a package whose `[source] root` names another
/// directory (`module.manifest.source-root`) has its files listed under
/// `src/`, and `display` and `disk_path` name them as they are on disk.
#[derive(Clone, Default)]
pub struct DiskSources {
    root: PathBuf,
    files: Vec<SourceEntry>,
    /// The source root on disk, when it is not `src`.
    src: Option<String>,
    /// Files no disk holds, such as a doc test's program or an editor overlay.
    synthetic: Vec<(String, Arc<[u8]>)>,
    /// The set's name across runs (`SourceSet::identity`): a hash of the
    /// package directory's real path, of a single file's, or standard
    /// input's one name; `None` for a REPL session or a broken manifest.
    identity: Option<Hash128>,
    /// Whether `retain` left files out (`SourceSet::partial`).
    partial: bool,
    /// By path, what the program `hd` found in each file that a disk holds.
    held: Arc<HashMap<String, Hash128>>,
    /// The bytes read so far, by path.
    read: Arc<std::sync::Mutex<HashMap<String, Arc<[u8]>>>>,
    /// The first file that held something else when it was read here.
    changed: Arc<OnceLock<String>>,
}

impl DiskSources {
    /// The files of a package under `directory`, which hold what has the
    /// hashes `held`.
    pub(crate) fn of(
        directory: &str,
        src: &str,
        paths: &[String],
        held: Option<&[Hash128]>,
    ) -> DiskSources {
        let mut identity = StableHasher::new("disk-sources");
        identity.str(directory);
        identity.str(src);
        let mut sources = DiskSources {
            root: PathBuf::from(directory),
            src: (src != "src").then(|| src.to_owned()),
            identity: Some(identity.finish()),
            ..DiskSources::default()
        };
        sources.files = (0..)
            .zip(paths)
            .map(|(i, path)| SourceEntry {
                path: path.clone(),
                stamp: match held {
                    Some(held) => held.get(i).copied().unwrap_or_default(),
                    None => content_stamp(&sources.read(path).unwrap_or_default()),
                },
            })
            .collect();
        let held = sources.files.iter().map(|e| (e.path.clone(), e.stamp));
        sources.held = Arc::new(held.collect());
        sources
    }

    /// A single-file source set holding `bytes`: FILE on disk (`cli.file.run`)
    /// when `target` is `Some`, or standard input (`cli.stdin.program`) as a
    /// synthetic `main.hd` when `None`.
    pub(crate) fn single(target: Option<&Path>, bytes: &[u8]) -> Result<DiskSources, String> {
        let (root, name, identity) = match target {
            Some(target) => {
                let root = target
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let name = target
                    .file_name()
                    .ok_or("not a file")?
                    .to_string_lossy()
                    .into_owned();
                let identity = hd_run::canonicalize(target).ok().map(|real| {
                    let mut h = StableHasher::new("disk-file");
                    h.str(&real.to_string_lossy());
                    h.finish()
                });
                (root.to_path_buf(), name, identity)
            }
            None => (
                std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                "main.hd".to_owned(),
                Some(StableHasher::new("disk-stdin").finish()),
            ),
        };
        let mut sources = DiskSources {
            root,
            identity,
            ..DiskSources::default()
        };
        sources.add_synthetic(&name, bytes);
        Ok(sources)
    }

    /// An empty source set rooted at `cwd`, for a REPL session outside any
    /// package (`cli.repl.outside`).
    pub(crate) fn empty(cwd: &Path) -> DiskSources {
        DiskSources {
            root: cwd.to_path_buf(),
            ..DiskSources::default()
        }
    }

    /// Keeps the files whose package-relative path `keep` accepts.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.files.len();
        self.files.retain(|e| keep(&e.path));
        self.partial |= self.files.len() < before;
    }

    /// Returns a borrowed view when no filter/overlay applies, else a cloned
    /// `DiskSources` with `library_only`, `without`, `overlays`, and `partial`
    /// applied. Cost: O(1) when unmodified, O(N) otherwise.
    pub(crate) fn with_modifications(
        &self,
        library_only: bool,
        partial: bool,
        without: &[String],
        overlays: &[(String, Vec<u8>)],
    ) -> Cow<'_, Self> {
        if !library_only && (!partial || self.partial) && without.is_empty() && overlays.is_empty()
        {
            return Cow::Borrowed(self);
        }
        let mut copy = self.clone();
        if library_only {
            copy.retain(|p| hd_project::role_of(p) == hd_project::Role::Lib);
        }
        if !without.is_empty() {
            let skip: HashSet<&str> = without.iter().map(String::as_str).collect();
            copy.retain(|p| !skip.contains(p));
        }
        if partial {
            copy.partial = true;
        }
        for (path, bytes) in overlays {
            copy.set_bytes(path, bytes);
        }
        Cow::Owned(copy)
    }

    /// Adds a file no disk holds, listed at `path` (a doc test's program,
    /// `docs/compiler/tir.md` §4.13.9).
    pub fn add_synthetic(&mut self, path: &str, text: impl AsRef<[u8]>) {
        let text = text.as_ref();
        self.files.push(SourceEntry {
            path: path.to_owned(),
            stamp: content_stamp(text),
        });
        self.files.sort_stable_by(|a, b| a.path.cmp(&b.path));
        self.synthetic.push((path.to_owned(), Arc::from(text)));
    }

    /// Replaces the listed file at `path` with `bytes`, or inserts a synthetic
    /// entry if `path` is not yet listed. Non-source overlays (such as an
    /// edited `hd.toml` during `hd check --fix`) are readable via `read()`
    /// without being added to the `.hd` source listing.
    pub(crate) fn set_bytes(&mut self, path: &str, bytes: &[u8]) {
        self.synthetic.retain(|(p, _)| p != path);
        if let Some(e) = self.files.iter_mut().find(|e| e.path == path) {
            e.stamp = content_stamp(bytes);
            self.synthetic.push((path.to_owned(), Arc::from(bytes)));
        } else if Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("hd"))
            || path.starts_with("repl#")
        {
            self.add_synthetic(path, bytes);
        } else {
            self.synthetic.push((path.to_owned(), Arc::from(bytes)));
        }
    }

    /// Removes a file that `add_synthetic` added, such as a REPL input
    /// that did not join its session.
    pub fn remove_synthetic(&mut self, path: &str) {
        self.files.retain(|e| e.path != path);
        self.synthetic.retain(|(p, _)| p != path);
    }

    /// A listed path as it is on disk, relative to the package directory.
    pub fn display(&self, path: &str) -> String {
        match (&self.src, path.strip_prefix("src/")) {
            (Some(dir), Some(rest)) => format!("{dir}/{rest}"),
            _ => path.to_owned(),
        }
    }

    /// Where a listed path is on disk.
    pub fn disk_path(&self, path: &str) -> PathBuf {
        self.root.join(self.display(path))
    }

    /// Whether a file read from disk held something else than when loaded.
    pub(crate) fn changed(&self) -> bool {
        self.has_read_errors()
    }
}

impl SourceSet for DiskSources {
    fn list(&self) -> Vec<SourceEntry> {
        self.files.clone()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        if let Some((_, text)) = self.synthetic.iter().find(|(p, _)| p == path) {
            return Some(text.clone());
        }
        drop(hd_base::trace::span("read", || format!("source {path}")));
        if let Some(bytes) = self.read.lock().ok().and_then(|m| m.get(path).cloned()) {
            return Some(bytes);
        }
        let bytes: Arc<[u8]> = Arc::from(read_regular(&self.disk_path(path))?);
        if (self.held.get(path)).is_some_and(|held| *held != content_stamp(&bytes)) {
            let _ = self.changed.set(self.display(path));
        }
        if let Ok(mut m) = self.read.lock() {
            m.insert(path.to_owned(), Arc::clone(&bytes));
        }
        Some(bytes)
    }
    /// The bytes kept of a file that is UTF-8 are its text's from here on, so
    /// the process holds each file once.
    fn text(&self, path: &str) -> Option<Arc<str>> {
        let bytes = self.read(path)?;
        let text: Arc<str> = Arc::from(String::from_utf8_lossy(&bytes));
        if let Ok(mut read) = self.read.lock()
            && let Some(kept) = read.get_mut(path)
            && Arc::ptr_eq(kept, &bytes)
            && **kept == *text.as_bytes()
        {
            *kept = Arc::from(Arc::clone(&text));
        }
        Some(text)
    }
    fn identity(&self) -> Option<Hash128> {
        self.identity
    }
    fn partial(&self) -> bool {
        self.partial
    }
    fn has_read_errors(&self) -> bool {
        self.changed.get().is_some()
    }
    fn read_error(&self) -> Option<String> {
        let file = self.changed.get()?;
        Some(format!(
            "`{file}` changed while the command ran; run it again"
        ))
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        Some(Arc::new(self.clone()))
    }
}

/// The bytes of `path` if it is a regular file (after links), else `None`
/// without opening it.
pub(crate) fn read_regular(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    std::fs::read(path).ok()
}

// Stamps exist only on Unix; elsewhere every file is read, as before.
#[cfg(all(test, unix))]
mod stamp_tests {
    use super::*;
    use hd_testkit::Scratch;

    /// A file that holds something else than the program `hd` found stops the
    /// run, and nothing is kept of it.
    #[test]
    fn a_file_that_changed_since_the_load_is_an_error() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "disk-changed",
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        let file = dir.join("src/lib.hd");
        std::fs::write(&file, "pub fn f() -> i32: 1\n").expect("write");
        let mut sources = DiskSources::of(
            &dir.to_string_lossy(),
            "src",
            &["src/lib.hd".to_owned()],
            None,
        );
        // Simulate lazy load where bytes were hashed but not yet buffered.
        sources.read = Arc::default();
        std::fs::write(&file, "pub fn f() -> i32: 2\n").expect("write");
        assert!(!sources.changed());
        let _ = sources.read("src/lib.hd");
        assert!(sources.changed());
        assert!(
            sources
                .read_error()
                .expect("error")
                .contains("changed while the command ran")
        );
    }
}

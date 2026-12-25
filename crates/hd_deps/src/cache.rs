//! What the system does for the package stage's version cache
//! (`cli.cache.*`, `selfhost/src/deps/cache.hd`): scratch directories, the
//! permissions of its entries, and the removal of one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The cache directory (`cli.cache.directory`), as the command resolved
/// it.
#[derive(Clone, Debug)]
pub struct Cache {
    root: PathBuf,
}

/// A scratch directory under the cache's `tmp`, on the file system of its
/// entries so that an entry moves into place in one rename. It is removed
/// when dropped.
pub struct Scratch {
    pub path: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = remove_tree(&self.path);
    }
}

impl Scratch {
    /// A fresh scratch directory in `parent`.
    pub(crate) fn new(parent: &Path) -> Result<Scratch, String> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!(
            "{}-{nanos}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = parent.join(name);
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Scratch { path })
    }
}

impl Cache {
    #[must_use]
    pub fn new(root: PathBuf) -> Cache {
        Cache { root }
    }

    /// A fresh scratch directory.
    pub fn scratch(&self) -> Result<Scratch, String> {
        Scratch::new(&self.root.join("tmp"))
    }
}

#[cfg(unix)]
pub(crate) fn set_read_only(path: &Path, read_only: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::fs::symlink_metadata(path)?.is_dir();
    let mode = match (dir, read_only) {
        (true, true) => 0o555,
        (true, false) => 0o755,
        (false, true) => 0o444,
        (false, false) => 0o644,
    };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
pub(crate) fn set_read_only(path: &Path, read_only: bool) -> std::io::Result<()> {
    let mut p = std::fs::metadata(path)?.permissions();
    p.set_readonly(read_only);
    std::fs::set_permissions(path, p)
}

/// Removes a directory that may hold read-only entries, never following a
/// symbolic link.
pub fn remove_tree(path: &Path) -> std::io::Result<()> {
    fn writable(dir: &Path) {
        let _ = set_read_only(dir, false);
        // cost: removal only, proportional to the tree it deletes.
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    writable(&e.path());
                } else if cfg!(not(unix)) && e.file_type().is_ok_and(|t| t.is_file()) {
                    let _ = set_read_only(&e.path(), false);
                }
            }
        }
    }
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_dir() => {
            writable(path);
            std::fs::remove_dir_all(path)
        }
        _ => std::fs::remove_file(path),
    }
}

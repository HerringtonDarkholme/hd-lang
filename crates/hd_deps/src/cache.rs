//! The removal of a tree of the version cache (`selfhost/src/deps/cache.hd`),
//! whose entries are read-only.

use std::path::Path;

#[cfg(unix)]
fn set_writable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::fs::symlink_metadata(path)?.is_dir();
    let mode = if dir { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

// Windows has only the read-only attribute, so clearing it opens no file to
// other users, as it would on Unix.
#[cfg(not(unix))]
#[allow(clippy::permissions_set_readonly_false)]
fn set_writable(path: &Path) -> std::io::Result<()> {
    let mut p = std::fs::metadata(path)?.permissions();
    p.set_readonly(false);
    std::fs::set_permissions(path, p)
}

/// Removes a directory that may hold read-only entries, never following a
/// symbolic link.
pub fn remove_tree(path: &Path) -> std::io::Result<()> {
    fn writable(dir: &Path) {
        let _ = set_writable(dir);
        // cost: removal only, proportional to the tree it deletes.
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    writable(&e.path());
                } else if cfg!(not(unix)) && e.file_type().is_ok_and(|t| t.is_file()) {
                    let _ = set_writable(&e.path());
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

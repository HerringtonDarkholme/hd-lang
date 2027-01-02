//! `hd_testkit` (dev only): test helpers for the compiler's Rust tests.
//! `node` finds the Node the repository pins (`.node-version`).
//! `builds` compiles the programs that a test runs, and `suites` is the process
//! that does (`selfhost/src/suites`). `cdylib` builds a test's C-ABI library with
//! an installed toolchain's `rustc`, never a rustup proxy.

use std::ops::Deref;
use std::path::{Path, PathBuf};

use hd_features as _;

pub mod builds;
pub mod cdylib;
pub mod node;
#[cfg(target_os = "macos")]
pub mod pipe_race;
pub mod stage;
mod suites;

pub use stage::native_companion;

// `host_binding!`, written by `selfhost/src/bin/bindings_files.hd`.
include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../target/stages/bindings.files"
));

/// Holds the encoded package host `contract` to `contracts/NAME.contract`,
/// whose companion [`host_binding`] gives, and generates that twice alike.
/// `HD_BLESS=1` rewrites it, and the stages then need a build.
///
/// # Panics
/// They differ.
pub fn same_contract(name: &str, contract: &[u8]) {
    assert_eq!(native_companion(contract), native_companion(contract));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("contracts")
        .join(format!("{name}.contract"));
    if std::env::var_os("HD_BLESS").is_some() {
        std::fs::write(&path, contract).expect("bless");
    }
    assert!(
        std::fs::read(&path).is_ok_and(|kept| kept == contract),
        "{} is stale; rerun with HD_BLESS=1",
        path.display()
    );
}

/// A fresh scratch directory that removes itself, read-only entries
/// included, when it drops, so a test run leaves nothing under
/// `target/tmp`. It derefs to its path.
///
/// `base` is the caller's `env!("CARGO_TARGET_TMPDIR")`; `name` must be
/// unique per test within one test binary, so parallel tests never share a
/// directory. The process id joins the name, so concurrently running test
/// binaries (parallel `cargo test` runs) never share one either: without
/// it, one process's `clear` or drop would remove the directory out from
/// under another process's running child, failing it with whatever syscall
/// lost the race (`ENOENT`, `EINVAL`, ...). The id goes before any file
/// extension (`conformance-7.json` becomes `conformance-7-<pid>.json`),
/// since callers such as the Node hosts match on it.
#[derive(Debug)]
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    /// Creates an empty directory `base/name-PID` (before any file
    /// extension, as `unmade` does), replacing a leftover.
    ///
    /// # Panics
    /// If the directory cannot be made.
    #[must_use]
    pub fn new(base: &str, name: &str) -> Scratch {
        let scratch = Scratch::unmade(base, name);
        std::fs::create_dir_all(&scratch.path).expect("scratch directory");
        scratch
    }

    /// Names a directory `base/name-PID` without creating it (before any
    /// file extension: `conformance-7.json` becomes
    /// `conformance-7-<PID>.json`); it is removed on drop like a made one.
    /// For output paths and caches that a command creates itself.
    #[must_use]
    pub fn unmade(base: &str, name: &str) -> Scratch {
        let unique = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
                format!("{stem}-{}.{ext}", std::process::id())
            }
            _ => format!("{name}-{}", std::process::id()),
        };
        let scratch = Scratch {
            path: Path::new(base).join(unique),
        };
        scratch.clear();
        scratch
    }

    /// The conventional build-cache directory of a package under test: the
    /// path with the extension `cache`, beside it. It is removed too.
    #[must_use]
    pub fn cache(&self) -> PathBuf {
        self.path.with_extension("cache")
    }

    /// Removes everything under the directory and its cache, then the
    /// directory itself.
    pub fn clear(&self) {
        let _ = remove_tree(&self.path);
        let _ = remove_tree(&self.cache());
    }

    /// The directory's path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<std::ffi::OsStr> for Scratch {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.clear();
    }
}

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
fn remove_tree(path: &Path) -> std::io::Result<()> {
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

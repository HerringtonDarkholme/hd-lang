#![forbid(unsafe_code)]
//! `hd_testkit` (dev only): test helpers for the compiler's Rust tests.
//! `node` finds the Node the repository pins (`.node-version`).
//! `stages` runs the stage fixtures under each crate's `tests/cases/` (#675).
//! `runner` runs the jobs of a test runner written in hd beside each other and
//! answers what they ask, and `jobs` asks hd what else a test decides
//! (`selfhost/src/testkit`). [`CountingStore`] counts a warm run's cache lookups
//! for the cost tests. `cdylib` builds a test's C-ABI library with an installed
//! toolchain's `rustc`, never a rustup proxy.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_features as _;

pub mod cdylib;
mod flight;
mod jobs;
mod kept;
pub mod node;
#[cfg(target_os = "macos")]
pub mod pipe_race;
pub mod runner;
pub mod stages;
mod stdlib;
pub use flight::{FlightRun, SingleFlight};
pub use hd_stages::testing::install_lexer;

// `host_binding!`, written by `selfhost/src/bin/bindings_files.hd`.
include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../target/stages/bindings.files"
));
pub use jobs::{BenchmarkCase, benchmark_cases, benchmark_sources, std_archive};
pub use stdlib::{
    OverlayStore, copy_std_fixture, engine_file, engine_wasm, fresh_std_library, serial_host,
    std_library, std_sources, std_with, warm_std_store,
};

/// What the driver keeps of the file `text`.
///
/// # Panics
/// The front stage fails.
#[must_use]
pub fn file(text: &str) -> hd_base::syntax::columns::File {
    hd_driver::selfhost::file(text).unwrap_or_else(|why| panic!("{why}"))
}

/// The skim of `text`, as the driver makes it.
#[must_use]
pub fn file_skim(text: &str) -> Vec<u8> {
    file(text).skim().to_vec()
}

/// Gives `hd_project::deps` the embedded packages stage, on Node, in a test that calls
/// it.
pub fn install_packages() {
    hd_project::deps::install(hd_stages::testing::packages);
}

/// The Rust companion (`cli.host.package.native-artifact-companion`) of the
/// encoded package host `contract`, as `hd build` writes it.
///
/// # Errors
/// The contract is malformed, or Rust cannot name what it holds.
pub fn native_companion(contract: &[u8]) -> Result<String, String> {
    hd_stages::testing::host_abi().native_rust(contract)
}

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

/// A [`MemoryStore`] that counts its lookups
/// (Cost Model: a warm run's lookups do not grow with the program).
#[derive(Default)]
pub struct CountingStore {
    store: MemoryStore,
    gets: AtomicUsize,
}

impl CountingStore {
    /// Starts the count again from zero.
    pub fn reset(&self) {
        self.gets.store(0, Ordering::Relaxed);
    }

    /// The lookups since the last [`reset`](Self::reset).
    #[must_use]
    pub fn gets(&self) -> usize {
        self.gets.load(Ordering::Relaxed)
    }
}

impl CacheStore for CountingStore {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.store.get(kind, key)
    }
    fn put(&self, kind: EntryKind, key: &Hash128, bytes: &[u8]) {
        self.store.put(kind, key, bytes);
    }
    fn touch(&self, kind: EntryKind, key: &Hash128) {
        self.store.touch(kind, key);
    }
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
        let _ = hd_project::deps::cache::remove_tree(&self.path);
        let _ = hd_project::deps::cache::remove_tree(&self.cache());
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

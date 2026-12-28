#![forbid(unsafe_code)]
//! `hd_testkit` (dev only): the determinism matrix
//! (`docs/compiler/testing-the-compiler.md` §8.1). It runs one build under
//! several executors (serial orders and the pool) and compares bytes.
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
use hd_driver::Executor;
use hd_driver::sched::SerialOrder;
use hd_features as _;

pub mod cdylib;
mod jobs;
mod kept;
pub mod node;
#[cfg(target_os = "macos")]
pub mod pipe_race;
pub mod runner;
pub mod stages;
mod stdlib;
pub use hd_stages::host_binding;
pub use hd_stages::testing::install_lexer;
pub use jobs::{
    BenchmarkCase, Shape, benchmark_cases, benchmark_files, benchmark_sources, demote_module_doc,
    program, std_archive,
};
pub use stdlib::{
    copy_std_fixture, engine_file, engine_wasm, fresh_std_library, serial_host, std_library,
    std_sources, warm_std_store,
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
pub fn file_skim(text: &str) -> hd_base::syntax::FileSkim {
    Arc::unwrap_or_clone(file(text).skim)
}

/// Gives `hd_project::deps` the embedded packages stage, on Node, in a test that calls
/// it.
pub fn install_packages() {
    hd_project::deps::install(hd_stages::testing::packages);
}

/// What the `hd.toml` `text` says, for a test's package.
///
/// # Panics
/// The text does not parse.
#[must_use]
pub fn manifest(text: &str) -> hd_project::Manifest {
    install_packages();
    hd_project::deps::parse_manifest(text)
        .expect("a test's manifest parses")
        .manifest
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

/// A store, by default a [`MemoryStore`], that counts its lookups and the
/// bytes they returned
/// (Cost Model: a warm run's lookups do not grow with the program).
pub struct CountingStore<S = MemoryStore> {
    store: S,
    gets: AtomicUsize,
    bytes: AtomicUsize,
}

impl Default for CountingStore {
    fn default() -> Self {
        Self::over(MemoryStore::default())
    }
}

impl<S> CountingStore<S> {
    /// Counts the lookups in `store`.
    pub fn over(store: S) -> Self {
        Self {
            store,
            gets: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }

    /// Starts both counts again from zero.
    pub fn reset(&self) {
        self.gets.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
    }

    /// The lookups since the last [`reset`](Self::reset).
    #[must_use]
    pub fn gets(&self) -> usize {
        self.gets.load(Ordering::Relaxed)
    }

    /// The bytes those lookups returned.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }
}

impl<S: CacheStore> CacheStore for CountingStore<S> {
    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        let got = self.store.get(kind, key);
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.bytes
            .fetch_add(got.as_ref().map_or(0, |b| b.len()), Ordering::Relaxed);
        got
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

/// A finished command's exit code and its standard output and error as
/// text.
#[derive(Debug)]
pub struct Ran {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

impl From<std::process::Output> for Ran {
    fn from(output: std::process::Output) -> Ran {
        Ran {
            code: output.status.code(),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

/// The executors of the matrix (§8.1): every serial order, shuffled with
/// several seeds, and the pool.
pub const EXECUTORS: [Executor; 7] = [
    Executor::Serial(SerialOrder::Fifo),
    Executor::Serial(SerialOrder::Priority),
    Executor::Serial(SerialOrder::Shuffled(1)),
    Executor::Serial(SerialOrder::Shuffled(2)),
    Executor::Serial(SerialOrder::Shuffled(0x5eed)),
    Executor::Pool(2),
    Executor::Pool(8),
];

/// Runs `build` under each executor; every run must produce equal bytes.
pub fn determinism_matrix(build: &dyn Fn(Executor) -> Vec<u8>) -> Result<(), String> {
    let first = build(EXECUTORS[0]);
    for e in &EXECUTORS[1..] {
        if build(*e) != first {
            return Err(format!("output differs under {e:?}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::determinism_matrix;
    use hd_cache::MemoryStore;
    use hd_driver::{Executor, Goal, Host, build};
    use hd_project::MemorySources;

    fn sample(dir: &str) -> MemorySources {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir);
        let mut s = MemorySources::default();
        let mut stack: Vec<PathBuf> = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).expect("dir").flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "hd") {
                    let rel = p
                        .strip_prefix(&root)
                        .expect("root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    s.insert(&rel, &std::fs::read_to_string(&p).expect("read"));
                }
            }
        }
        s
    }

    fn wasm(src: &MemorySources, entry: &str, executor: Executor) -> Vec<u8> {
        wasm_on(&MemoryStore::default(), src, entry, executor)
    }

    fn wasm_on(
        store: &MemoryStore,
        src: &MemorySources,
        entry: &str,
        executor: Executor,
    ) -> Vec<u8> {
        let host = Host {
            executor,
            ..crate::serial_host(src, store)
        };
        let out = build(
            &host,
            "app",
            &Goal::Program {
                entry: entry.into(),
            },
        );
        assert!(out.diags.is_empty(), "{}", out.render());
        out.wasm.expect("wasm")
    }

    #[test]
    fn every_sample_is_byte_identical_under_every_executor() {
        let samples = [
            ("crates/hd_command/tests/cases/samples/std_types", "main"),
            ("crates/hd_command/tests/cases/samples/arith", "main"),
            ("crates/hd_command/tests/cases/samples/data", "main"),
            ("crates/hd_command/tests/cases/samples/generic", "main"),
            ("crates/hd_command/tests/cases/samples/trait", "main"),
            ("examples/package/src", "main"),
        ];
        // Each sample's matrix is independent, so the samples run side by side.
        let results: Vec<(&str, bool)> = std::thread::scope(|scope| {
            let handles: Vec<_> = samples
                .iter()
                .map(|(dir, entry)| {
                    scope.spawn(move || {
                        let src = sample(dir);
                        (*dir, determinism_matrix(&|e| wasm(&src, entry, e)).is_ok())
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("sample matrix"))
                .collect()
        });
        for (dir, identical) in results {
            assert!(identical, "{dir}");
        }
        assert!(determinism_matrix(&|e| format!("{e:?}").into_bytes()).is_err());
    }

    /// Real programs reach more of std than the samples do: generics, rows, suspension
    /// and formatting, read in an order that follows the program.
    #[test]
    fn bench_programs_are_byte_identical_under_every_executor() {
        let progs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/programs");
        // A store per executor: the first program prepares std cold under each.
        let stores = super::EXECUTORS.map(|e| (format!("{e:?}"), MemoryStore::default()));
        let store = |e: Executor| {
            let key = format!("{e:?}");
            &stores.iter().find(|(k, _)| *k == key).expect("executor").1
        };
        for name in [
            "closures",
            "integer-map-count",
            "nested-display",
            "task-pipeline",
        ] {
            let text = std::fs::read_to_string(progs.join(format!("{name}/main.hd")));
            let mut src = MemorySources::default();
            src.insert("main.hd", &text.expect("read"));
            let same = determinism_matrix(&|e| wasm_on(store(e), &src, "main", e));
            assert!(same.is_ok(), "{name}: {same:?}");
        }
    }
}

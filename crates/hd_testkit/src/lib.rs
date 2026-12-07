#![forbid(unsafe_code)]
//! `hd_testkit` (dev only): the determinism matrix
//! (`docs/compiler/testing-the-compiler.md` §8.1). It runs one build under
//! several executors (serial orders and the pool) and compares bytes.
//! `node` finds the Node the repository pins (`.node-version`).
//! `known_failures` reads the root `KNOWN_FAILURES.tsv` for the conformance
//! tiers. `stages` runs the stage fixtures under each crate's
//! `tests/cases/` (#675). [`CountingStore`] counts a warm run's cache
//! lookups for the cost tests. `cdylib` builds a test's C-ABI library with
//! an installed toolchain's `rustc`, never a rustup proxy.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::Executor;
use hd_sched::SerialOrder;

pub mod cdylib;
pub mod known_failures;
#[cfg(target_os = "macos")]
pub mod pipe_race;
pub use hd_node as node;
pub mod stages;

/// A [`MemoryStore`] that counts its lookups and the bytes they returned
/// (Cost Model: a warm run's lookups do not grow with the program).
#[derive(Default)]
pub struct CountingStore {
    store: MemoryStore,
    gets: AtomicUsize,
    bytes: AtomicUsize,
}

impl CountingStore {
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

impl CacheStore for CountingStore {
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

/// The host capability traits of conformance runtime profile `name`
/// (`spec/conformance/README.md` "Runtime Profiles"), as a build receives
/// them: the fixture's own traits it names, in module `module`, or the
/// prelude `Console`. `None` for `console`, the profile of a fixture that
/// names none, and for a name no profile has. Conformance fixtures
/// (`# fixture-runtime-profile:`) and stage cases (`# @profile:`) share it.
#[must_use]
pub fn profile_traits(name: &str, module: &str) -> Option<Vec<String>> {
    let own = |traits: &[&str]| Some(traits.iter().map(|t| format!("{module}.{t}")).collect());
    match name {
        "serde-vault" => own(&["Vault"]),
        "disposed-file" => own(&["Files", "FileHandle"]),
        "pending-gate" => own(&["Gate"]),
        "misbehaving-host" => own(&["Gauge"]),
        "raw-character-host" => own(&["CharSource"]),
        "special-float-host" => own(&["Sensor"]),
        "tick" | "pending-tick" => Some(vec![
            "std.console.Console".to_owned(),
            format!("{module}.Tick"),
        ]),
        _ => None,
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
        let _ = hd_deps::cache::remove_tree(&self.path);
        let _ = hd_deps::cache::remove_tree(&self.cache());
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
            ("examples/hello", "hello"),
            ("crates/hd_command/tests/cases/samples/arith", "main"),
            ("crates/hd_command/tests/cases/samples/data", "main"),
            ("crates/hd_command/tests/cases/samples/generic", "main"),
            ("crates/hd_command/tests/cases/samples/trait", "main"),
            ("examples/fib", "main"),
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
        let progs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/runtime/progs");
        // A store per executor: the first program prepares std cold under each.
        let stores = super::EXECUTORS.map(|e| (format!("{e:?}"), MemoryStore::default()));
        let store = |e: Executor| {
            let key = format!("{e:?}");
            &stores.iter().find(|(k, _)| *k == key).expect("executor").1
        };
        for name in ["closures", "map-count", "nested-display", "task-pipeline"] {
            let text = std::fs::read_to_string(progs.join(format!("{name}.hd")));
            let mut src = MemorySources::default();
            src.insert("main.hd", &text.expect("read"));
            let same = determinism_matrix(&|e| wasm_on(store(e), &src, "main", e));
            assert!(same.is_ok(), "{name}: {same:?}");
        }
    }
}

mod stdlib;
pub use stdlib::{
    demote_module_doc, engine_file, engine_wasm, serial_host, std_library, std_sources,
};

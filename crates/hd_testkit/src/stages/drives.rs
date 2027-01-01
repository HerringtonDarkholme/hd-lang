//! The runs of the driver that hd asks for in the compiler's own tests
//! (`selfhost/src/cases/builds.hd`): their sources, the store that they share,
//! the blobs that they leave, and the engines that run their modules.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use hd_base::Hash128;
use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::command::{CommandRun, StdPackage};
use hd_driver::host::RawDriverOut;
use hd_driver::testing::{edit_stage, with_host_call_counts};
use hd_driver::{Counters, Executor, Host, WasmTarget};
use hd_project::{MemorySources, SourceEntry, SourceSet};
use serde::{Deserialize, Serialize};

use super::{Native, node_host};
use crate::runner::{self, Answer};

/// The store every run of the process shares, so that std is prepared once per
/// build setting. Each run is a [run](crate::SingleFlight::run) of it.
pub fn shared_store() -> &'static crate::SuiteStore {
    static STORE: OnceLock<crate::SuiteStore> = OnceLock::new();
    STORE.get_or_init(crate::suite_store)
}

/// What hd asks beside files (`Ask` of `selfhost/src/cases/asks.hd` and of
/// `selfhost/src/checks/bench.hd`).
#[derive(Deserialize)]
pub enum Ask {
    Drive {
        on: Drive,
    },
    Blob {
        run: usize,
        blob: u32,
    },
    Printed {
        run: usize,
        blob: u32,
        end: usize,
    },
    StdText {
        path: String,
    },
    Looked {
        run: usize,
        kind: String,
    },
    Calls {
        run: usize,
    },
    Files {
        run: usize,
    },
    Stored {
        store: Store,
    },
    Copy {
        from: Store,
        to: Store,
        kinds: Vec<String>,
    },
    Entry {
        store: Store,
        kind: String,
        key: String,
    },
    Put {
        store: Store,
        kind: String,
        key: String,
    },
    Execute {
        run: usize,
        blob: u32,
        native: bool,
        chosen: Option<String>,
    },
}

/// The store of a run (`Store` of `selfhost/src/cases/builds.hd`).
#[derive(Clone, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Store {
    Shared,
    Own { name: String },
    OverStd { name: String },
}

/// What a run is over (`Drive` of `selfhost/src/cases/builds.hd`).
#[derive(Deserialize)]
pub struct Drive {
    store: Store,
    threads: usize,
    timed: bool,
    hash_seed: u64,
    edited: u8,
    std: Vec<(String, String)>,
    leaf: Option<String>,
    sets: Vec<Vec<(String, String)>>,
    wasm64: bool,
    deltas: Vec<(usize, u32)>,
}

/// An entry of a store (`Entry` of `selfhost/src/checks/bench.hd`).
#[derive(Serialize)]
struct Entry {
    kind: &'static str,
    key: String,
    holds: String,
}

/// What a program did (`Ran` of `selfhost/src/cases/build.hd`).
#[derive(Serialize)]
enum Ran {
    Ended {
        exit: u8,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    Overran,
    Failed {
        why: String,
    },
}

/// A wall clock for the times of a run's tasks.
struct Wall(Instant);

impl hd_driver::Clock for Wall {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// How long a program may run on the shared host. One of a stage case runs in
/// milliseconds; one that overruns fails alone.
const LIMIT: Duration = Duration::from_mins(1);

/// A store of one job.
struct Own {
    store: crate::OverlayStore<'static>,
    /// The entries that runs wrote and a check has asked for.
    told: Vec<(EntryKind, Hash128)>,
}

impl Own {
    /// What runs wrote since the last call.
    fn news(&mut self) -> Vec<(EntryKind, Hash128)> {
        let news = self.store.memory().drain_new();
        self.told.extend(&news);
        news
    }

    fn get(&self, kind: EntryKind, key: &Hash128) -> Option<Arc<[u8]>> {
        self.store.memory().get(kind, key)
    }
}

/// One run, and what the host counted in it.
struct Driven {
    out: RawDriverOut,
    /// The requests of the coordinator's thread, by their opcodes.
    calls: Vec<usize>,
    /// The files that were read of each source set, std last.
    files: Vec<Vec<String>>,
}

/// The runs of one job, by their number.
#[derive(Default)]
pub struct Drives<'a> {
    runs: Vec<Driven>,
    own: BTreeMap<Store, Own>,
    /// The host of every run, for a test in Rust that has one.
    host: Option<&'a Host<'a>>,
    /// What the inputs of a session before this one left, for such a test.
    deltas: &'a [Arc<[u8]>],
}

/// A source set that says which of its files were read.
struct Seen<'a> {
    files: &'a dyn SourceSet,
    read: Mutex<Vec<String>>,
}

impl SourceSet for Seen<'_> {
    fn has_read_errors(&self) -> bool {
        self.files.has_read_errors()
    }
    fn read_error(&self) -> Option<String> {
        self.files.read_error()
    }
    fn list(&self) -> Vec<SourceEntry> {
        self.files.list()
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.says(path);
        self.files.read(path)
    }
    fn precomputed_skim(&self, path: &str) -> Option<&[u8]> {
        self.files.precomputed_skim(path)
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        self.says(path);
        self.files.text(path)
    }
    fn identity(&self) -> Option<Hash128> {
        self.files.identity()
    }
    fn partial(&self) -> bool {
        self.files.partial()
    }
    fn detach(&self) -> Option<Arc<dyn SourceSet + Send>> {
        self.files.detach()
    }
}

impl Seen<'_> {
    fn says(&self, path: &str) {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.push(path.to_owned());
    }
}

impl<'a> Drives<'a> {
    /// Runs on `host`, after the inputs of a session that left `deltas`.
    pub(super) fn on(host: &'a Host<'a>, deltas: &'a [Arc<[u8]>]) -> Self {
        Self {
            host: Some(host),
            deltas,
            ..Self::default()
        }
    }

    /// What the store had for the run `run`, and had not.
    pub fn counters(&self, run: usize) -> Result<Counters, String> {
        Ok(self.run(run)?.out.counters.clone())
    }

    /// The answer to `request`: a file below `tests`, or about a run. One that
    /// panics fails its job, and the others go on.
    pub(super) fn serve(&mut self, tests: &Path, native: Native, request: &[u8]) -> Vec<u8> {
        runner::serve(tests, request, &mut |ask, rest| {
            runner::caught(|| self.answer(native, ask, rest))?
        })
    }

    pub fn answer(&mut self, native: Native, ask: Ask, rest: &[u8]) -> Answer {
        Ok(Some(match ask {
            Ask::Drive { on } => {
                let out = self.drive(&on, rest)?;
                let run = u32::try_from(self.runs.len()).expect("few runs");
                let answer = [&run.to_le_bytes(), &out.out.reply[..]].concat();
                self.runs.push(out);
                answer
            }
            Ask::Blob { run, blob } => self.blob(run, blob)?.to_vec(),
            Ask::Printed { run, blob, end } => {
                let wasm = self.blob(run, blob)?;
                json(&printed(wasm.get(..end).ok_or("the module is shorter")?)?)
            }
            Ask::StdText { path } => {
                let text = crate::std_library().text(&path);
                text.ok_or_else(|| format!("no std module `{path}`"))?
                    .as_bytes()
                    .to_vec()
            }
            Ask::Looked { run, kind } => {
                let counters = &self.run(run)?.out.counters;
                json(&(counters.hit(&kind), counters.miss(&kind)))
            }
            Ask::Calls { run } => json(&self.run(run)?.calls),
            Ask::Files { run } => json(&self.run(run)?.files),
            Ask::Stored { store } => {
                let own = self.own(&store)?;
                // cost: one hash of each entry that the runs since the last ask wrote.
                let news = own.news().into_iter().filter_map(|(kind, key)| {
                    let bytes = own.get(kind, &key)?;
                    let holds = hex(hd_base::hash128(&bytes));
                    Some(Entry {
                        kind: kind.as_str(),
                        key: hex(key),
                        holds,
                    })
                });
                json(&news.collect::<Vec<_>>())
            }
            Ask::Copy { from, to, kinds } => {
                let from = self.own(&from)?;
                from.news();
                let takes = |kind: EntryKind| kinds.iter().any(|k| k == kind.as_str());
                let all: Vec<_> = (from.told.iter())
                    .filter(|(kind, _)| kinds.is_empty() || takes(*kind))
                    .filter_map(|(kind, key)| Some((*kind, *key, from.get(*kind, key)?)))
                    .collect();
                let to = self.own(&to)?;
                for (kind, key, bytes) in all {
                    to.store.put(kind, &key, &bytes);
                }
                to.news();
                Vec::new()
            }
            Ask::Entry { store, kind, key } => {
                let (kind, key) = place(&kind, &key)?;
                let found = self.own(&store)?.store.get(kind, &key);
                found.ok_or("the store has no such entry")?.to_vec()
            }
            Ask::Put { store, kind, key } => {
                let (kind, key) = place(&kind, &key)?;
                self.own(&store)?.store.put(kind, &key, rest);
                Vec::new()
            }
            Ask::Execute {
                run,
                blob,
                native: on_native,
                chosen,
            } => {
                let wasm = self.blob(run, blob)?;
                let ran = match chosen.as_deref() {
                    // Its functions may be in the form that only hd's own engine
                    // reads (`pkg.emit.direct`).
                    chosen if on_native => native(&wasm, chosen),
                    Some(tests) => node_host::run_tests(&wasm, tests, LIMIT),
                    None => node_host::run(&wasm, &[], LIMIT),
                };
                json(&match ran {
                    Ok(ran) => Ran::Ended {
                        exit: ran.exit,
                        stdout: ran.stdout,
                        stderr: ran.stderr,
                    },
                    Err(why) if why.starts_with(node_host::TIMED_OUT) => Ran::Overran,
                    Err(why) => Ran::Failed { why },
                })
            }
        }))
    }

    /// The blob `blob` that the run `run` left.
    pub fn blob(&self, run: usize, blob: u32) -> Result<Arc<[u8]>, String> {
        self.run(run)?.out.blobs.read_arc(blob)
    }

    fn run(&self, run: usize) -> Result<&Driven, String> {
        self.runs.get(run).ok_or_else(|| "no such run".to_owned())
    }

    /// The store `of` of this job.
    fn own(&mut self, of: &Store) -> Result<&mut Own, String> {
        if *of == Store::Shared {
            return Err("a check of the shared store sees what others write".to_owned());
        }
        Ok(self.own.entry(of.clone()).or_insert_with(|| {
            static EMPTY: OnceLock<MemoryStore> = OnceLock::new();
            let store = match of {
                Store::OverStd { .. } => crate::warm_std_store(),
                _ => crate::OverlayStore::new(EMPTY.get_or_init(MemoryStore::default)),
            };
            let told = Vec::new();
            Own { store, told }
        }))
    }

    /// One run for the request `job`. With modules of std of its own, std is its
    /// root.
    ///
    /// cost: with those, one listing of std.
    fn drive(&mut self, on: &Drive, job: &[u8]) -> Result<Driven, String> {
        static STD: OnceLock<StdPackage> = OnceLock::new();
        let library = match self.host {
            Some(host) => host.std,
            None => crate::std_library(),
        };
        let edited = crate::std_with(on.std.iter().map(|(path, text)| (&path[..], &text[..])));
        let own = if on.std.is_empty() {
            (self.host).map(|_| StdPackage::new(library, library.hash))
        } else {
            let hash = hd_driver::sources_hash(&edited, on.leaf.as_deref());
            Some(StdPackage::new(&edited, hash))
        };
        let std = own.as_ref().unwrap_or_else(|| {
            let library = crate::std_library();
            STD.get_or_init(|| StdPackage::new(library, library.hash))
        });
        let roots: Vec<MemorySources> = on.sets.iter().map(|files| sources(files)).collect();
        let mut listed: Vec<_> = roots.iter().map(SourceSet::list).collect();
        listed.push(std.listed.clone());
        let std_set: &dyn SourceSet = if on.std.is_empty() { library } else { &edited };
        let sets = (roots.iter().map(|set| set as &dyn SourceSet)).chain([std_set]);
        let seen = |files| Seen {
            files,
            read: Mutex::default(),
        };
        let seen: Vec<Seen<'_>> = sets.map(seen).collect();
        let deltas = (on.deltas.iter()).map(|(run, blob)| self.blob(*run, *blob));
        let mut deltas = deltas.collect::<Result<Vec<_>, _>>()?;
        deltas.extend(self.deltas.iter().cloned());
        let none = MemorySources::default();
        let shared = shared_store().run();
        if on.store != Store::Shared {
            self.own(&on.store)?;
        }
        let mut host = crate::serial_host(&none, &shared);
        let wall = Wall(Instant::now());
        if on.timed {
            host.clock = &wall;
        }
        if on.threads > 1 {
            host.executor = Executor::Pool(on.threads);
        }
        if let Some(own) = self.own.get(&on.store) {
            host.store = &own.store;
        }
        let run = CommandRun {
            std,
            sets: seen.iter().map(|set| set as _).collect(),
            listed,
            target: if on.wasm64 {
                WasmTarget::Wasm64
            } else {
                WasmTarget::Wasm32
            },
            deltas: &deltas,
            positions: false,
            job,
        };
        let set = |edited, seed| {
            if on.edited != 0 {
                edit_stage(edited);
            }
            if on.hash_seed != 0 {
                hd_base::set_hash_seed(seed);
            }
        };
        set(on.edited, on.hash_seed);
        let (out, calls) = with_host_call_counts(|| run.go(self.host.unwrap_or(&host)));
        set(0, 0);
        let read = |set: Seen<'_>| {
            set.read
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner)
        };
        Ok(Driven {
            out,
            calls: calls.to_vec(),
            files: seen.into_iter().map(read).collect(),
        })
    }
}

fn hex(key: Hash128) -> String {
    format!("{:032x}", key.0)
}

fn place(kind: &str, key: &str) -> Result<(EntryKind, Hash128), String> {
    let kind = EntryKind::ALL.into_iter().find(|k| k.as_str() == kind);
    let key = u128::from_str_radix(key, 16).map_err(|e| e.to_string())?;
    Ok((kind.ok_or("no such kind of entry")?, Hash128(key)))
}

fn sources(files: &[(String, String)]) -> MemorySources {
    let mut sources = MemorySources::default();
    for (path, text) in files {
        sources.insert(path, text);
    }
    sources
}

/// The lines that `wasm` prints as, each with the byte it starts at.
fn printed(wasm: &[u8]) -> Result<Vec<(u64, String)>, String> {
    let mut storage = String::new();
    let lines = wasmprinter::Config::new()
        .offsets_and_lines(wasm, &mut storage)
        .map_err(|e| e.to_string())?;
    Ok(lines
        .filter_map(|(at, line)| Some((at?, line.trim().to_owned())))
        .collect())
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("text and numbers are JSON")
}

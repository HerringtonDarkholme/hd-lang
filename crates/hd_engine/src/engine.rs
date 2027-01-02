//! An engine and its options.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

#[cfg(feature = "compiler")]
use crate::Module;
use crate::Result;
use crate::compile::Options;

/// The code of a module that now runs, for what tells a profiler of the system the
/// functions' names and places.
#[derive(Debug)]
pub struct Loaded<'a> {
    pub code: &'a [u8],
    /// Where in `code` the entry of each function that the host calls starts, and
    /// each function, by its index.
    pub entries: &'a [[u8; 4]],
    pub funcs: &'a [[u8; 4]],
    /// Where the part of a function that seldom runs starts, and whose it is.
    pub colds: &'a [[[u8; 4]; 2]],
    /// What the module's section of names has.
    pub names: &'a [u8],
}

/// Hears of each module of an engine before it runs, once. Why it cannot is why the
/// module does not load.
pub type Profiler = fn(&Loaded<'_>) -> Result<(), String>;

/// Machine code that outlives a process, for the compiles of one module after
/// another: each function's, by the hash of what it was made of, and which of
/// them the last module had. The engine runs what `get` returns, so that must
/// be what `insert` was given. Only the thread that asked for the module calls
/// these.
pub trait CodeStore {
    fn get(&mut self, key: &[u8]) -> Option<&[u8]>;
    fn insert(&mut self, key: &[u8], code: Vec<u8>);
    /// Learns that so many more functions were translated, to find out their
    /// keys: the others are as the last module had them.
    fn translated(&mut self, _functions: usize) {}
    /// What the last module was linked of, which [`CodeStore::get`] has the
    /// code of.
    fn last(&self) -> Option<&[u8]>;
    /// Puts another in its place.
    fn set_last(&mut self, module: Vec<u8>);
}

#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) options: Options,
    pub(crate) stack: usize,
    pub(crate) frames: usize,
    pub(crate) profiler: Option<Profiler>,
    pub(crate) records: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config::new()
    }
}

impl Config {
    #[must_use]
    pub fn new() -> Config {
        Config {
            options: Options {
                epochs: false,
                counts: false,
                records: false,
                linked: false,
                threads: usize::MAX,
            },
            stack: 512 << 10,
            frames: 20,
            profiler: None,
            records: None,
        }
    }

    pub fn epoch_interruption(&mut self, on: bool) -> &mut Self {
        self.options.epochs = on;
        self
    }

    pub fn consume_fuel(&mut self, on: bool) -> &mut Self {
        self.options.counts = on;
        self
    }

    /// Has code record how often each part of it runs, in a file in the folder
    /// `dir` for each module that this process loads: for each function, how
    /// often it started, then how often what is after each `loop`, `if`,
    /// `else`, `end` and `br_if` of it ran. In a section `hd.counts` of the
    /// module, they are what its code is laid out by
    /// (`Module.counts` of `selfhost/src/qbe/module.hd`).
    pub fn record(&mut self, dir: &Path) -> &mut Self {
        self.options.records = true;
        self.records = Some(dir.to_owned());
        self
    }

    /// Takes modules that hd's own link wrote for this engine, whose program is
    /// not checked. No module from elsewhere may go to such an engine.
    pub fn linked(&mut self, on: bool) -> &mut Self {
        self.options.linked = on;
        self
    }

    /// How many threads compile a module, at most: as many as there are cores
    /// unless this says fewer.
    pub fn compile_threads(&mut self, count: usize) -> &mut Self {
        self.options.threads = count.max(1);
        self
    }

    /// Who hears of each module of this engine, if anyone does.
    pub fn profiler(&mut self, profiler: Option<Profiler>) -> &mut Self {
        self.profiler = profiler;
        self
    }

    pub fn max_wasm_stack(&mut self, bytes: usize) -> &mut Self {
        self.stack = bytes;
        self
    }

    /// The most frames of the stack that a trace reads. A body that is in place
    /// of its call is in the trace too, and takes none.
    pub fn wasm_backtrace_max_frames(&mut self, count: Option<NonZeroUsize>) -> &mut Self {
        self.frames = count.map_or(0, NonZeroUsize::get);
        self
    }
}

pub(crate) struct Inner {
    pub config: Config,
    /// Precomputed compatibility digest (`Engine::compatibility`), computed
    /// once per engine instead of re-hashing `HD_ENGINE_SOURCES` on every load.
    compatibility: u64,
    /// What the host counts up to stop code that runs.
    pub epoch: AtomicU64,
}

fn static_compatibility_hasher() -> DefaultHasher {
    static BASE: OnceLock<DefaultHasher> = OnceLock::new();
    BASE.get_or_init(|| {
        let mut hash = DefaultHasher::new();
        // The code depends on the sources of the engine and of QBE, the host
        // target, and the page alignment baked into serialized images.
        env!("HD_ENGINE_SOURCES").hash(&mut hash);
        std::env::consts::ARCH.hash(&mut hash);
        std::env::consts::OS.hash(&mut hash);
        crate::os::page_size().hash(&mut hash);
        hash
    })
    .clone()
}

fn compute_compatibility(options: &Options) -> u64 {
    let mut hash = static_compatibility_hasher();
    (options.epochs, options.counts, options.records).hash(&mut hash);
    hash.finish()
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

impl Default for Engine {
    fn default() -> Engine {
        let config = Config::new();
        let compatibility = compute_compatibility(&config.options);
        Engine(Arc::new(Inner {
            config,
            compatibility,
            epoch: AtomicU64::new(0),
        }))
    }
}

impl Engine {
    /// An engine, if the processor has what QBE writes.
    pub fn new(config: &Config) -> Result<Engine> {
        crate::arch::check_cpu()?;
        let compatibility = compute_compatibility(&config.options);
        Ok(Engine(Arc::new(Inner {
            config: config.clone(),
            compatibility,
            epoch: AtomicU64::new(0),
        })))
    }

    /// How many threads compile a module, at most.
    #[must_use]
    pub fn compile_threads(&self) -> usize {
        self.0.config.options.threads
    }

    /// Whether its code counts the instructions that it runs
    /// ([`Config::consume_fuel`]).
    #[must_use]
    pub fn counts(&self) -> bool {
        self.0.config.options.counts
    }

    pub fn increment_epoch(&self) {
        self.0.epoch.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn same(a: &Engine, b: &Engine) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }

    /// The image of a module, for [`Module::deserialize`].
    #[cfg(feature = "compiler")]
    pub fn precompile_module(&self, wasm: &[u8]) -> Result<Vec<u8>> {
        Module::new(self, wasm)?.serialize()
    }

    /// What two engines have in common if one takes the other's images.
    #[must_use]
    pub fn precompile_compatibility_hash(&self) -> impl Hash + use<> {
        self.compatibility()
    }

    /// Stands for the version of this engine and the options that code depends on:
    /// an image names that of the engine which runs it.
    #[must_use]
    pub fn compatibility(&self) -> u64 {
        self.0.compatibility
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine")
    }
}

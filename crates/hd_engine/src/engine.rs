//! An engine and its options, named as Wasmtime names them. An option that
//! chooses between Cranelift's ways of compiling has nothing to choose here.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::compile::Options;
use crate::{Error, Module, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptLevel {
    None,
    Speed,
    SpeedAndSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfilingStrategy {
    None,
    PerfMap,
    JitDump,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inlining {
    No,
    Yes,
    IntraModule,
}

/// Where instances' memory comes from. Address space is reserved for each
/// instance here, and kept for the next one, whichever is chosen.
#[derive(Clone, Debug, Default)]
pub enum InstanceAllocationStrategy {
    #[default]
    OnDemand,
    Pooling(PoolingAllocationConfig),
}

/// The bounds of Wasmtime's pool, which nothing here has.
#[derive(Clone, Debug, Default)]
pub struct PoolingAllocationConfig {}

macro_rules! no_choice {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $ty:ty),*);)*) => {
        $($(#[$doc])* pub fn $name(&mut self, $($arg: $ty),*) -> &mut Self {
            $(let _ = $arg;)*
            self
        })*
    };
}

impl PoolingAllocationConfig {
    no_choice! {
        total_core_instances(count: u32);
        total_stacks(count: u32);
        total_memories(count: u32);
        max_memories_per_module(count: u32);
        max_memory_size(bytes: usize);
        total_tables(count: u32);
        table_elements(count: usize);
        max_core_instance_size(bytes: usize);
    }
}

/// Machine code that outlives a process, by the hash of what it was made of:
/// each function's, and which of them the last module had. The engine runs what
/// `get` returns, so that must be what `insert` was given, as Cranelift asks of
/// one too. Only the thread that asked for a module calls these.
pub trait CacheStore: Send + Sync + std::fmt::Debug {
    fn get(&self, key: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>>;
    fn insert(&self, key: &[u8], value: Vec<u8>) -> bool;
}

#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) options: Options,
    pub(crate) stack: usize,
    pub(crate) frames: usize,
    pub(crate) store: Option<Arc<dyn CacheStore>>,
    pub(crate) records: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config::new()
    }
}

impl Config {
    /// An engine built with `HD_ENGINE_RECORDS=DIR` records in the folder DIR
    /// ([`Config::record`]), as `scripts/engine-profile.sh` has one do.
    #[must_use]
    pub fn new() -> Config {
        let records = option_env!("HD_ENGINE_RECORDS").map(PathBuf::from);
        Config {
            options: Options {
                epochs: false,
                counts: false,
                records: records.is_some(),
                parallel: true,
            },
            stack: 512 << 10,
            frames: 20,
            store: None,
            records,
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
    /// (`selfhost/src/qbe/counts.hd`).
    pub fn record(&mut self, dir: &Path) -> &mut Self {
        self.options.records = true;
        self.records = Some(dir.to_owned());
        self
    }

    pub fn parallel_compilation(&mut self, on: bool) -> &mut Self {
        self.options.parallel = on;
        self
    }

    pub fn max_wasm_stack(&mut self, bytes: usize) -> &mut Self {
        self.stack = bytes;
        self
    }

    pub fn wasm_backtrace_max_frames(&mut self, count: Option<NonZeroUsize>) -> &mut Self {
        self.frames = count.map_or(0, NonZeroUsize::get);
        self
    }

    /// Only this machine's supported target.
    pub fn target(&mut self, triple: &str) -> Result<&mut Self> {
        let host_arch = std::env::consts::ARCH;
        let host_os = std::env::consts::OS;
        let host_key = format!("{host_arch}-{host_os}");
        let listed = include_str!("../targets")
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .any(|l| l == host_key);
        let os_tag = if host_os == "macos" {
            "darwin"
        } else {
            host_os
        };
        if listed && triple.starts_with(host_arch) && triple.contains(os_tag) {
            return Ok(self);
        }
        Err(Error::msg(format!("no code for {triple}")))
    }

    pub fn enable_incremental_compilation(
        &mut self,
        store: Arc<dyn CacheStore>,
    ) -> Result<&mut Self> {
        self.store = Some(store);
        Ok(self)
    }

    no_choice! {
        wasm_gc(on: bool);
        wasm_multi_value(on: bool);
        wasm_bulk_memory(on: bool);
        wasm_threads(on: bool);
        shared_memory(on: bool);
        wasm_extended_const(on: bool);
        wasm_memory64(on: bool);
        wasm_tail_call(on: bool);
        wasm_wide_arithmetic(on: bool);
        wasm_simd(on: bool);
        wasm_multi_memory(on: bool);
        memory_reservation(bytes: u64);
        memory_reservation_for_growth(bytes: u64);
        macos_use_mach_ports(on: bool);
        async_stack_size(bytes: usize);
        cranelift_opt_level(level: OptLevel);
        profiler(strategy: ProfilingStrategy);
        generate_address_map(on: bool);
        compiler_inlining(inlining: Inlining);
        allocation_strategy(strategy: InstanceAllocationStrategy);
    }

    /// # Safety
    /// None is needed: no flag of Cranelift has an effect.
    #[allow(unsafe_code)]
    pub unsafe fn cranelift_flag_enable(&mut self, flag: &str) -> &mut Self {
        let _ = flag;
        self
    }
}

pub(crate) struct Inner {
    pub config: Config,
    /// What the host counts up to stop code that runs.
    pub epoch: AtomicU64,
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

impl Default for Engine {
    fn default() -> Engine {
        Engine(Arc::new(Inner {
            config: Config::new(),
            epoch: AtomicU64::new(0),
        }))
    }
}

impl Engine {
    /// An engine, if the processor has what QBE writes.
    pub fn new(config: &Config) -> Result<Engine> {
        crate::arch::check_cpu()?;
        Ok(Engine(Arc::new(Inner {
            config: config.clone(),
            epoch: AtomicU64::new(0),
        })))
    }

    pub fn increment_epoch(&self) {
        self.0.epoch.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn same(a: &Engine, b: &Engine) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }

    /// The image of a module, for [`Module::deserialize`].
    pub fn precompile_module(&self, wasm: &[u8]) -> Result<Vec<u8>> {
        Module::new(self, wasm)?.serialize()
    }

    /// What two engines have in common if one takes the other's images.
    #[must_use]
    pub fn precompile_compatibility_hash(&self) -> impl Hash + use<> {
        self.compatibility()
    }

    pub(crate) fn compatibility(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        // The code depends on the sources of the engine and of QBE, the host
        // target, and the page alignment baked into serialized images.
        env!("HD_ENGINE_SOURCES").hash(&mut hash);
        std::env::consts::ARCH.hash(&mut hash);
        std::env::consts::OS.hash(&mut hash);
        crate::os::page_size().hash(&mut hash);
        let options = &self.0.config.options;
        (options.epochs, options.counts, options.records).hash(&mut hash);
        hash.finish()
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine")
    }
}

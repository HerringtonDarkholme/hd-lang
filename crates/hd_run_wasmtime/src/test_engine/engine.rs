use hd_base::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hd_cache::MemoryStore;
use wasmtime::{InstanceAllocationStrategy, InstancePre, Linker, PoolingAllocationConfig};

use crate::host::{Host, define_test};
use crate::{EngineConfig, Module, RuntimeProfile, WasmtimeEngine};
use hd_run::Grants;

/// Test-only providers are explicit, and never accepted by ordinary engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TestHostKind {
    Unit,
    Integration,
    Doc(RuntimeProfile),
}

impl TestHostKind {
    pub(crate) fn profile(self) -> RuntimeProfile {
        match self {
            Self::Doc(profile) => profile,
            Self::Unit | Self::Integration => RuntimeProfile::Default,
        }
    }
}

/// Slots bound simultaneous stores, not the amount of committed memory.
#[derive(Clone, Copy, Debug)]
pub struct TestPoolConfig {
    pub workers: u32,
    pub shrink_spares: u32,
}

pub(crate) struct Inner {
    pub(crate) engine: Arc<wasmtime::Engine>,
    pub(crate) config: EngineConfig,
    cache: crate::cache::ModuleCache,
    /// The engine of the programs that start threads. The pool has a slot
    /// per case that runs at once, and such a program has as many instances
    /// as it has live threads, so its instances are allocated on demand, as
    /// an ordinary run's are (`module.rt.thread.spawn`).
    threaded: OnceLock<Result<Arc<Inner>, String>>,
}

impl Inner {
    fn new(base: &mut wasmtime::Config, config: EngineConfig) -> Result<Self, String> {
        let code = crate::code_cache::configure(base);
        let engine = Arc::new(wasmtime::Engine::new(base).map_err(|error| error.to_string())?);
        crate::runtime::epochs::register(&engine)?;
        Ok(Self {
            cache: crate::cache::ModuleCache::new(&engine, code, config.compilation_jobs),
            config,
            engine,
            threaded: OnceLock::new(),
        })
    }
}

#[derive(Clone)]
pub struct TestEngine(pub(crate) Arc<Inner>);

pub(crate) struct Compiled {
    report: Option<crate::checked_report::Report>,
    pub(crate) module: Arc<wasmtime::Module>,
    pub(crate) engine: Arc<Inner>,
    pub(crate) prepared: Mutex<HashMap<TestHostKind, Pre>>,
}

/// A program's imports, resolved once per host kind.
#[derive(Clone)]
pub(crate) enum Pre {
    /// Every import, which the workers' instances share.
    Shared(InstancePre<Host>),
    /// A program that starts threads: each instance adds its own heap
    /// (`module.rt.thread.heap`), and its threads link as it does.
    Heap(Linker<Host>, Arc<wasmtime::Module>, TestHostKind),
}

#[derive(Clone)]
pub struct TestModule(pub(crate) Arc<Compiled>);

#[derive(Clone)]
pub struct PreparedTest {
    pub(crate) report: Option<crate::checked_report::Report>,
    pub(crate) engine: Arc<Inner>,
    pub(crate) pre: Pre,
}

impl TestEngine {
    pub fn new(config: EngineConfig, pool: TestPoolConfig) -> Result<Self, String> {
        // Every case has a time limit the host enforces while it computes
        // (`report_timeout`, `--time-limit`): its code has epoch checks.
        let config = EngineConfig {
            epochs: true,
            ..config
        };
        if pool.workers == 0 {
            return Err("the test pool needs at least one worker".into());
        }
        let slots = pool
            .workers
            .checked_add(pool.shrink_spares)
            .ok_or_else(|| "the test pool slot count overflows".to_owned())?;
        let memories = slots
            .checked_mul(3)
            .ok_or_else(|| "the test memory slot count overflows".to_owned())?;
        // The engine stays per `TestEngine`: pool slots bound simultaneous
        // stores, so sharing the pool would merge independent capacity
        // contracts. Only compiled modules are shared, per engine below.
        let mut base = crate::wasmtime_config(config);
        let mut allocator = PoolingAllocationConfig::default();
        allocator
            .total_core_instances(slots)
            // Exchange and heap, plus the optional wide-value shadow stack.
            .total_memories(memories)
            // See `crates/hd_wasm/DESIGN.md` §23.2.
            .max_memories_per_module(3)
            .total_tables(slots)
            // The function table has no limit of its own (#1568, DESIGN.md
            // §23.8); wasmtime's defaults (20,000 table elements, 1 MiB of
            // instance metadata, about 32 bytes per function) refused a
            // program with 32,786 functions. Both now allow 2^17 functions.
            .table_elements(1 << 17)
            .max_core_instance_size(1 << 22);
        // These are virtual reservations, not eagerly committed 4 GiB heaps.
        base.memory_reservation(1 << 32)
            .memory_reservation_for_growth(0)
            .allocation_strategy(InstanceAllocationStrategy::Pooling(allocator));
        Ok(Self(Arc::new(Inner::new(&mut base, config)?)))
    }

    /// The engine that runs `wasm`: the pool, or the one for programs that
    /// start threads, which import their heap (`module.rt.thread.heap`).
    /// Cost: one read of the import section, and one more engine for all
    /// the threaded programs.
    fn engine_of(&self, wasm: &[u8]) -> Result<&Arc<Inner>, String> {
        let threads = hd_run::module_imports(wasm)?
            .iter()
            .any(|(module, name)| module == "hd:rt" && name == "heap");
        if !threads {
            return Ok(&self.0);
        }
        self.0
            .threaded
            .get_or_init(|| {
                let config = self.0.config;
                Inner::new(&mut crate::wasmtime_config(config), config).map(Arc::new)
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Compiles once per engine; kind-specific imports are checked while
    /// preparing. Identical bytes return the shared compilation.
    pub fn compile(&self, wasm: &[u8]) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            inner.cache.get_or_compile(&inner.engine, wasm)
        })
    }

    /// Compile a test program whose Cranelift pack can span source edits.
    /// In-process module reuse still requires identical Wasm bytes.
    pub fn compile_test(
        &self,
        wasm: &[u8],
        program: hd_base::Hash128,
    ) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            inner.cache.test_program(&inner.engine, wasm, program)
        })
    }

    /// [`TestEngine::compile`] for a module hd built itself, the property
    /// engine (`std.testing.engine`): a warm run loads its whole image and
    /// translates no function (`code_cache::compile_image`).
    pub fn compile_image(&self, wasm: &[u8]) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            inner.cache.compile_image(&inner.engine, wasm).map(Arc::new)
        })
    }

    fn module(
        &self,
        wasm: &[u8],
        compile: impl FnOnce(&Inner) -> wasmtime::Result<Arc<wasmtime::Module>>,
    ) -> Result<TestModule, String> {
        if wasm.get(..4) != Some(b"\0asm") {
            return Err("not a Wasm module".into());
        }
        let engine = self.engine_of(wasm)?;
        let module = compile(engine).map_err(|error| format!("{error:#}"))?;
        Ok(TestModule(Arc::new(Compiled {
            report: crate::checked_report::Report::read(wasm),
            module,
            engine: Arc::clone(engine),
            prepared: Mutex::default(),
        })))
    }

    /// Resolves one import table per program/kind, shared by every worker.
    pub fn prepare(&self, module: &TestModule, kind: TestHostKind) -> Result<PreparedTest, String> {
        let engine = &module.0.engine;
        let threaded = self.0.threaded.get().and_then(|inner| inner.as_ref().ok());
        if !Arc::ptr_eq(&self.0, engine) && !threaded.is_some_and(|t| Arc::ptr_eq(t, engine)) {
            return Err("the test module belongs to a different engine".into());
        }
        let mut prepared = module
            .0
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let pre = if let Some(pre) = prepared.get(&kind) {
            pre.clone()
        } else {
            let mut linker = Linker::new(&engine.engine);
            define_test(&mut linker, &module.0.module, kind)?;
            let heap = module.0.module.imports().any(|i| i.ty().memory().is_some());
            let pre = if heap {
                Pre::Heap(linker, Arc::clone(&module.0.module), kind)
            } else {
                Pre::Shared(
                    linker
                        .instantiate_pre(&module.0.module)
                        .map_err(|error| format!("{error:#}"))?,
                )
            };
            prepared.insert(kind, pre.clone());
            pre
        };
        Ok(PreparedTest {
            report: module.0.report.clone(),
            engine: Arc::clone(engine),
            pre,
        })
    }
}

/// A package executable compiled once, on an ordinary on-demand engine.
/// Running it cannot exhaust a parent's test-pool slot while that case waits.
#[derive(Clone)]
pub struct NamedProgram {
    pub(crate) name: String,
    pub(crate) code: NamedCode,
}

#[derive(Clone)]
pub(crate) enum NamedCode {
    Native {
        engine: Arc<WasmtimeEngine>,
        module: Arc<Module>,
        grants: Grants,
        /// The libraries of its C-bound root traits (`crate::native::c`).
        c: Arc<[crate::native::c::Library]>,
    },
    Command {
        program: String,
        args: Vec<String>,
    },
}

impl NamedProgram {
    /// Compiles `wasm` as the child `name` with `grants` and `c`, the
    /// libraries the invoker selected for the child's C-bound root traits,
    /// which each run of the child binds before its guest starts
    /// (`cli.host.c.create`).
    pub fn compile_with_c(
        config: EngineConfig,
        name: String,
        wasm: &[u8],
        grants: Grants,
        c: Vec<crate::native::c::Library>,
    ) -> Result<Self, String> {
        let engine = Arc::new(WasmtimeEngine::new(config)?);
        let module = Arc::new(
            engine
                .load(wasm, &MemoryStore::default())
                .map_err(|error| format!("{error:?}"))?,
        );
        Ok(Self {
            name,
            code: NamedCode::Native {
                engine,
                module,
                grants,
                c: Arc::from(c),
            },
        })
    }

    /// A named child supplied by another engine's process launcher. Its
    /// configuration remains owned by the caller for the test session.
    #[must_use]
    pub fn command(name: String, program: String, args: Vec<String>) -> Self {
        Self {
            name,
            code: NamedCode::Command { program, args },
        }
    }
}

/// Per-host cwd avoids process-global chdir, including concurrent packages.
#[derive(Clone)]
pub struct TestEnvironment {
    pub cwd: PathBuf,
    pub program: String,
    pub children: Vec<NamedProgram>,
}

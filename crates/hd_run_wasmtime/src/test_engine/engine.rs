use hd_base::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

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
    /// Every case has a time limit the host enforces while it computes
    /// (`report_timeout`, `--time-limit`): its code has epoch checks.
    fn timed(config: EngineConfig) -> EngineConfig {
        EngineConfig {
            epochs: true,
            ..config
        }
    }

    /// Reads what `store` keeps of the machine code of test program `program`
    /// on a thread, for [`TestEngine::compile_test`] on an engine with these
    /// settings.
    pub fn read_ahead(
        store: hd_cache::DiskStore,
        config: EngineConfig,
        pool: TestPoolConfig,
        program: hd_base::Hash128,
    ) {
        let settings = move || {
            let mut base = Self::settings(Self::timed(config), pool).ok()?;
            crate::code_cache::configure_with(&mut base).ok()?;
            Some(base)
        };
        if let Some(packs) = crate::code_cache::owned(store) {
            crate::code_cache::read_ahead(packs, settings, program);
        }
    }

    /// The settings of an engine for `pool`'s cases.
    fn settings(config: EngineConfig, pool: TestPoolConfig) -> Result<wasmtime::Config, String> {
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
            // No case runs on a stack of its own.
            .total_stacks(0)
            .total_memories(memories)
            // See `crates/hd_wasm/DESIGN.md` §23.2.
            .max_memories_per_module(3)
            // As far as the reservation goes, so that a Wasm64 case's heap
            // passes 4 GiB, which is wasmtime's default here.
            .max_memory_size(
                usize::try_from(crate::engine::MEMORY_RESERVATION)
                    .map_err(|error| error.to_string())?,
            )
            .total_tables(slots)
            // The function table has no limit of its own (#1568, DESIGN.md
            // §23.8); wasmtime's defaults (20,000 table elements, 1 MiB of
            // instance metadata, about 32 bytes per function) refused a
            // program with 32,786 functions. Both now allow 2^17 functions.
            .table_elements(1 << 17)
            .max_core_instance_size(1 << 22);
        base.memory_reservation_for_growth(0)
            .allocation_strategy(InstanceAllocationStrategy::Pooling(allocator));
        Ok(base)
    }

    pub fn new(config: EngineConfig, pool: TestPoolConfig) -> Result<Self, String> {
        let config = Self::timed(config);
        let mut base = Self::settings(config, pool)?;
        let code = crate::code_cache::configure(&mut base);
        let engine = Arc::new(wasmtime::Engine::new(&base).map_err(|error| error.to_string())?);
        crate::runtime::epochs::register(&engine)?;
        Ok(Self(Arc::new(Inner {
            cache: crate::cache::ModuleCache::new(&engine, code, config.compilation_jobs),
            config,
            engine,
        })))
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
        let module = compile(&self.0).map_err(|error| format!("{error:#}"))?;
        Ok(TestModule(Arc::new(Compiled {
            report: crate::checked_report::Report::read(wasm),
            module,
            engine: Arc::clone(&self.0),
            prepared: Mutex::default(),
        })))
    }

    /// Resolves one import table per program/kind, shared by every worker.
    pub fn prepare(&self, module: &TestModule, kind: TestHostKind) -> Result<PreparedTest, String> {
        if !Arc::ptr_eq(&self.0, &module.0.engine) {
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
            let mut linker = Linker::new(&self.0.engine);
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
            engine: Arc::clone(&self.0),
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

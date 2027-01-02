use hd_base::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use hd_engine::{InstancePre, Linker};

use crate::host::{Host, define_test};
use crate::{EngineConfig, RuntimeProfile};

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

pub(crate) struct Inner {
    pub(crate) engine: Arc<hd_engine::Engine>,
    pub(crate) config: EngineConfig,
    cache: crate::cache::ModuleCache,
}

#[derive(Clone)]
pub struct TestEngine(pub(crate) Arc<Inner>);

pub(crate) struct Compiled {
    report: Option<crate::checked_report::Report>,
    pub(crate) module: Arc<hd_engine::Module>,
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
    Heap(Linker<Host>, Arc<hd_engine::Module>, TestHostKind),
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
    pub fn new(config: EngineConfig) -> Result<Self, String> {
        // Every case has a time limit the host enforces while it computes
        // (`report_timeout`, `--time-limit`): its code has epoch checks.
        let config = EngineConfig {
            epochs: true,
            ..config
        };
        // The engine stays per `TestEngine`, so its modules go with it.
        let engine = hd_engine::Engine::new(&crate::engine_config(config));
        let engine = Arc::new(engine.map_err(|error| error.to_string())?);
        crate::runtime::epochs::register(&engine)?;
        Ok(Self(Arc::new(Inner {
            cache: crate::cache::ModuleCache::default(),
            config,
            engine,
        })))
    }

    /// Compiles once per engine; kind-specific imports are checked while
    /// preparing. Identical bytes return the shared compilation.
    pub fn compile(&self, wasm: &[u8]) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            inner.cache.get_or_compile(&inner.engine, None, wasm)
        })
    }

    /// Compile a test program whose pack can span source edits.
    /// In-process module reuse still requires identical Wasm bytes.
    pub fn compile_test(
        &self,
        wasm: &[u8],
        program: hd_base::Hash128,
    ) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            (inner.cache).get_or_compile(&inner.engine, Some(program), wasm)
        })
    }

    /// [`TestEngine::compile`] for a module hd built itself, the property
    /// engine (`std.testing.engine`): a warm run loads its whole image and
    /// translates no function (`code_cache::compile_image`).
    pub fn compile_image(&self, wasm: &[u8]) -> Result<TestModule, String> {
        self.module(wasm, |inner| {
            crate::code_cache::compile_image(&inner.engine, wasm).map(Arc::new)
        })
    }

    /// The test program whose code hd made for this engine, with epoch checks.
    ///
    /// # Safety
    /// As [`crate::run_native`].
    #[allow(unsafe_code)]
    pub unsafe fn load(&self, native: &hd_run::artifact::Native) -> Result<TestModule, String> {
        // SAFETY: the caller's contract.
        let module = unsafe { crate::precompiled::map(&self.0.engine, native) }
            .map_err(|error| format!("{error:#}"))?;
        Ok(self.compiled(Arc::new(module), &native.metadata))
    }

    fn compiled(&self, module: Arc<hd_engine::Module>, metadata: &[u8]) -> TestModule {
        TestModule(Arc::new(Compiled {
            report: crate::checked_report::Report::read(metadata),
            module,
            engine: Arc::clone(&self.0),
            prepared: Mutex::default(),
        }))
    }

    fn module(
        &self,
        wasm: &[u8],
        compile: impl FnOnce(&Inner) -> hd_engine::Result<Arc<hd_engine::Module>>,
    ) -> Result<TestModule, String> {
        if wasm.get(..4) != Some(b"\0asm") {
            return Err("not a Wasm module".into());
        }
        let module = compile(&self.0).map_err(|error| format!("{error:#}"))?;
        Ok(self.compiled(module, wasm))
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
            let heap = module.0.module.imports().any(|i| {
                i.ty().memory().is_some() || (i.module() == "hd:rt" && i.name() == "thread_spawn")
            });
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

/// A program that a test case may start by name, as a process of its own.
#[derive(Clone)]
pub struct NamedProgram {
    pub name: String,
    /// What is started for it, with the words that come before the command's own.
    pub program: String,
    pub args: Vec<String>,
}

/// Per-host cwd avoids process-global chdir, including concurrent packages.
#[derive(Clone)]
pub struct TestEnvironment {
    pub cwd: PathBuf,
    pub program: String,
    pub children: Vec<NamedProgram>,
}

impl TestEnvironment {
    /// The child `name`.
    pub(crate) fn named(&self, name: &str) -> Option<&NamedProgram> {
        self.children.iter().find(|child| child.name == name)
    }
}

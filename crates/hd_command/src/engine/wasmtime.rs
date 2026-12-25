//! The wasmtime engine behind `--engine wasmtime`, built with the
//! `wasmtime` feature. `no_wasmtime.rs` has the same items for a build
//! without it; `engine.rs` picks one and holds the rest of engine
//! selection.

use std::sync::OnceLock;

use hd_run::{HostSetup, RunEnd};

use super::{CaseRun, HostCase, ProgramLimits, TestEnv, TestPrograms};

mod stage;

/// Why this build lacks the engine: nothing, it has it.
pub(crate) const UNAVAILABLE: Option<&str> = None;

/// A test module prepared for the engine's workers.
pub(crate) type Prepared = hd_run_wasmtime::PreparedTest;

/// The named child programs of a test run: name, module and grants. They
/// stay typed here; only Node needs a scratch-file configuration.
pub(crate) struct Programs {
    pub(crate) native: Vec<(String, Vec<u8>, hd_run::Grants, Vec<crate::node::CLibrary>)>,
    node: Option<crate::node::Programs>,
}

impl Programs {
    pub(crate) fn new(
        list: Vec<super::TestProgram>,
        cwd: &std::path::Path,
    ) -> Result<Self, String> {
        let (node, native): (Vec<_>, Vec<_>) = list
            .into_iter()
            .partition(|child| child.engine == super::EngineKind::Node);
        let node = if node.is_empty() {
            None
        } else {
            Some(crate::node::Programs::new(&node, cwd)?)
        };
        Ok(Self {
            native: native
                .into_iter()
                .map(|child| (child.name, child.wasm, child.grants, child.c))
                .collect(),
            node,
        })
    }
}

/// The selected C libraries as the Wasmtime host takes them.
fn libraries(c: &[crate::node::CLibrary]) -> Vec<hd_run_wasmtime::native::c::Library> {
    c.iter()
        .map(|l| hd_run_wasmtime::native::c::Library {
            module: l.module.clone(),
            path: l.path.clone(),
            name: l.name.clone(),
            package: l.package.clone(),
            triple: l.triple.clone(),
        })
        .collect()
}

/// The code cache of this command's wasmtime engines
/// (`docs/compiler/engines-and-test-runner.md` §18.2): compiled functions
/// kept in the compiled cache, under its cap, while the value lives. An
/// engine made after it reuses the functions an earlier run compiled.
pub(crate) fn code_cache() -> Option<hd_run_wasmtime::CodeCache> {
    hd_run_wasmtime::install_code_cache(crate::open_disk_store())
}

/// One engine and compiled child-program list for a package's test run.
pub(crate) struct Session {
    engine: hd_run_wasmtime::TestEngine,
    /// The property engine's module, on a pool of its own: one instance per
    /// worker, outside the test pool (`std.testing.engine`).
    property: Option<hd_run_wasmtime::PreparedTest>,
    children: Vec<hd_run_wasmtime::NamedProgram>,
    _code: Option<hd_run_wasmtime::CodeCache>,
}

impl Session {
    pub(crate) fn new(
        level: hd_driver::OptLevel,
        jobs: usize,
        programs: Option<&TestPrograms>,
        property: Option<&[u8]>,
    ) -> Result<Self, String> {
        let code = code_cache();
        let mut config = hd_run_wasmtime::EngineConfig::pipeline(level);
        config.compilation_jobs = jobs;
        let workers = u32::try_from(jobs).map_err(|_| "too many test workers")?;
        let engine = hd_run_wasmtime::TestEngine::new(
            config,
            hd_run_wasmtime::TestPoolConfig {
                workers,
                shrink_spares: workers,
            },
        )?;
        let children = match programs {
            Some(TestPrograms::Wasmtime(programs)) => {
                let mut children = programs
                    .native
                    .iter()
                    .map(|(name, wasm, grants, c)| {
                        hd_run_wasmtime::NamedProgram::compile_with_c(
                            config,
                            name.clone(),
                            wasm,
                            grants.clone(),
                            libraries(c),
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(node) = &programs.node {
                    for (name, args) in node.commands() {
                        children.push(hd_run_wasmtime::NamedProgram::command(
                            name.clone(),
                            crate::node::node_program().to_string_lossy().into_owned(),
                            args.clone(),
                        ));
                    }
                }
                children
            }
            None => Vec::new(),
            Some(TestPrograms::Node(_)) => {
                return Err("internal: Node child programs on Wasmtime".into());
            }
        };
        let property = match property {
            Some(wasm) => {
                let pool = hd_run_wasmtime::TestEngine::new(
                    config,
                    hd_run_wasmtime::TestPoolConfig {
                        workers,
                        shrink_spares: 0,
                    },
                )?;
                let module = pool.compile_image(wasm)?;
                Some(pool.prepare(&module, hd_run_wasmtime::TestHostKind::Unit)?)
            }
            None => None,
        };
        Ok(Self {
            engine,
            property,
            children,
            _code: code,
        })
    }

    pub(crate) fn prepare(
        &self,
        wasm: &[u8],
        integration: bool,
        program: hd_base::Hash128,
    ) -> Result<Prepared, String> {
        let module = self.engine.compile_test(wasm, program)?;
        let kind = if integration {
            hd_run_wasmtime::TestHostKind::Integration
        } else {
            hd_run_wasmtime::TestHostKind::Unit
        };
        self.engine.prepare(&module, kind)
    }

    pub(crate) fn run(
        &self,
        prepared: &Prepared,
        env: &TestEnv<'_>,
        cases: &[HostCase],
        next: &dyn Fn() -> Option<usize>,
        limits: ProgramLimits,
        mut done: &mut dyn FnMut(CaseRun),
    ) -> Result<(), String> {
        let cwd = match env.cwd {
            Some(cwd) => cwd.to_path_buf(),
            None => std::env::current_dir().map_err(|error| error.to_string())?,
        };
        let children = if env.programs.is_some() {
            self.children.clone()
        } else {
            Vec::new()
        };
        // One property engine instance for this worker's cases, made at its
        // first property case.
        let mut property = None;
        while let Some(k) = next() {
            let case = &cases[k];
            if case.case.seed.is_some() && property.is_none() {
                let prepared = self
                    .property
                    .as_ref()
                    .ok_or("internal: no property engine was built")?;
                property = Some(std::rc::Rc::new(std::cell::RefCell::new(
                    hd_run_wasmtime::testing::PropertyEngine::new(prepared)?,
                )));
            }
            let setup = HostSetup {
                grants: case.grants.clone(),
                limits: limits.into(),
                args: Vec::new(),
                program: case.program.clone(),
            };
            let environment = hd_run_wasmtime::TestEnvironment {
                cwd: cwd.clone(),
                program: case.program.clone(),
                children: children.clone(),
            };
            let mut runner = hd_run_wasmtime::NativeBodyRunner::new(
                prepared.clone(),
                case.case.clone(),
                environment,
                setup,
            );
            if env.durable {
                runner = runner.isolating_steps();
            }
            let engine = property.clone().filter(|_| case.case.seed.is_some());
            hd_run_wasmtime::testing::execute_case(&case.case, &mut runner, engine, &mut done)?;
        }
        Ok(())
    }
}

/// Runs a built program to its end with the process's standard streams.
/// An unhandled Ctrl-C ends `hd` by its signal (`cli.cancel.kill`), so
/// the run sets no interrupt, and its code has no epoch checks unless its
/// time limit or sampling needs them. The C providers `c` are bound before
/// the guest starts (`hd_run_wasmtime::RunOptions::c`).
#[allow(unsafe_code)]
pub(crate) fn run(
    level: hd_driver::OptLevel,
    image: hd_run::artifact::Image<'_>,
    host: &HostSetup,
    c: &[crate::node::CLibrary],
    sampling: Option<&std::path::Path>,
    durable: Option<&super::DurableEngine>,
) -> Result<RunEnd, String> {
    let _code = match image {
        hd_run::artifact::Image::Wasm(_) => code_cache(),
        hd_run::artifact::Image::Native(_) => None,
    };
    let mut config =
        hd_run_wasmtime::EngineConfig::run(level, host.limits.wall_ms, sampling.is_some());
    config.compilation_jobs = crate::default_jobs();
    let _configured = hd_base::trace::span("engine", || {
        format!("wasmtime OptLevel::{:?}", config.cranelift_opt)
    });
    let io = hd_run_wasmtime::HostIo::process();
    let libraries = libraries(c);
    let options = hd_run_wasmtime::RunOptions {
        sample: sampling,
        c: &libraries,
        engine: durable,
        ..Default::default()
    };
    match image {
        hd_run::artifact::Image::Wasm(wasm) => {
            hd_run_wasmtime::run_wasm(config, wasm, host, io, &options)
        }
        // SAFETY: the CLI only passes an explicitly selected native
        // artifact or its own build/install output, held open for this run.
        // Its writers publish replacements instead of modifying existing
        // mapped files; each library is one the root manifest consented to.
        hd_run::artifact::Image::Native(native) => unsafe {
            hd_run_wasmtime::run_native(native, host, io, &options)
        },
    }
}

pub(crate) fn native_key(epochs: bool) -> Result<hd_base::Hash128, String> {
    hd_run_wasmtime::precompile_key(epochs)
}
pub(crate) fn precompile(wasm: &[u8]) -> Result<Vec<u8>, String> {
    hd_run_wasmtime::precompile(wasm, crate::default_jobs(), false)
}
/// The image of a stage, which [`stage_runner`] loads; its code counts what it
/// runs when `metered`.
pub(crate) fn precompile_stage(wasm: &[u8], metered: bool) -> Result<Vec<u8>, String> {
    hd_run_wasmtime::precompile_stage(wasm, crate::default_jobs(), metered)
}
/// The key of a stage's image ([`precompile_stage`]).
pub(crate) fn stage_key(metered: bool) -> Result<hd_base::Hash128, String> {
    hd_run_wasmtime::stage_key(metered)
}
/// A build's release image (#2826): each function whose CLIF the last
/// build of `out` compiled too takes that build's machine code from the
/// code cache, so an edit recompiles only the functions it changed.
pub(crate) fn precompile_reusing(
    wasm: &[u8],
    out: &std::path::Path,
    epochs: bool,
) -> Result<Vec<u8>, String> {
    let _code = code_cache();
    let artifact = out.as_os_str().as_encoded_bytes();
    hd_run_wasmtime::precompile_reusing(wasm, crate::default_jobs(), artifact, epochs)
}

/// The stack a test worker thread needs to host a guest.
pub(crate) fn worker_stack(level: hd_driver::OptLevel) -> usize {
    hd_run_wasmtime::thread_stack(&hd_run_wasmtime::EngineConfig::pipeline(level))
}

/// The ported stages' programs (`crate::selfhost`), each loaded and linked
/// once for the process, by its first call: a command that links nothing
/// takes no time for the code stage.
struct Stages {
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
    /// Held while a program loads, so two threads do not both make its image.
    loading: std::sync::Mutex<()>,
    syntax: OnceLock<stage::SyntaxStage>,
    code: OnceLock<stage::front::FrontStage>,
    front: OnceLock<stage::front::FrontStage>,
    check: OnceLock<stage::front::FrontStage>,
    opt: OnceLock<stage::front::FrontStage>,
    /// The one program of a tool, when it runs one.
    tool: OnceLock<stage::front::FrontStage>,
}

impl Stages {
    /// What `held` holds, made of `program`'s image by the first call.
    /// cost: one mapping of the image, and its native compile where the cache
    /// has none, once per process.
    fn loaded<'a, T>(
        &self,
        held: &'a OnceLock<T>,
        program: hd_stages::Program,
        make: impl FnOnce(&'static str, hd_run_wasmtime::Stage) -> Result<T, String>,
    ) -> Result<&'a T, String> {
        if let Some(loaded) = held.get() {
            return Ok(loaded);
        }
        let _one = (self.loading.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(loaded) = held.get() {
            return Ok(loaded);
        }
        let name = program.name();
        let Some((_, image)) = self.images.iter().find(|(held, _)| *held == program) else {
            return Err(format!("the `{name}` program is not loaded"));
        };
        let program = image
            .file()
            .and_then(|path| load(name, &path))
            .and_then(|image| make(name, image))
            // A cache that takes no file is no bug of the compiler.
            .inspect_err(|why| (self.unusable)(why))?;
        Ok(held.get_or_init(|| program))
    }
}

#[allow(unsafe_code)]
fn load(name: &str, path: &std::path::Path) -> Result<hd_run_wasmtime::Stage, String> {
    let _span = hd_base::trace::span("phase", || format!("selfhost {name} load"));
    let native = hd_run::artifact::Native::open(path)?;
    // SAFETY: hd built this image into its own cache directory, or into a
    // folder this process made that only its user can open, and publishes a new file for every build, never rewriting a mapped one.
    unsafe { hd_run_wasmtime::Stage::load(name, &native) }
}

impl hd_driver::selfhost::StageRunner for Stages {
    fn syntax(
        &self,
        source: &std::sync::Arc<str>,
    ) -> Result<Option<hd_syntax::columns::Syntax>, String> {
        let make = |_: &str, image| stage::SyntaxStage::new(image);
        self.loaded(&self.syntax, hd_stages::Program::Syntax, make)?
            .syntax(source)
    }

    fn code(&self) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let make = stage::front::FrontStage::new;
        let loaded = self.loaded(&self.code, hd_stages::Program::Code, make)?;
        Ok(Box::new(loaded.start()?))
    }

    fn front(&self) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let make = stage::front::FrontStage::new;
        let loaded = self.loaded(&self.front, hd_stages::Program::Front, make)?;
        Ok(Box::new(loaded.start()?))
    }

    fn check(&self) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let make = stage::front::FrontStage::new;
        let loaded = self.loaded(&self.check, hd_stages::Program::Check, make)?;
        Ok(Box::new(loaded.start()?))
    }

    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let make = stage::front::FrontStage::new;
        let loaded = self.loaded(&self.opt, hd_stages::Program::Opt, make)?;
        Ok(Box::new(loaded.start_with(settings)?))
    }

    fn tool(
        &self,
        program: hd_stages::Program,
    ) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let loaded = self.loaded(&self.tool, program, stage::front::FrontStage::new)?;
        Ok(Box::new(loaded.start()?))
    }
}

/// The runner of `images`; `unusable` hears why one cannot be made or loaded.
pub(crate) fn stage_runner(
    images: Vec<(hd_stages::Program, crate::selfhost::Image)>,
    unusable: fn(&str),
) -> std::sync::Arc<dyn hd_driver::selfhost::StageRunner> {
    std::sync::Arc::new(Stages {
        images,
        unusable,
        loading: std::sync::Mutex::new(()),
        syntax: OnceLock::new(),
        code: OnceLock::new(),
        front: OnceLock::new(),
        check: OnceLock::new(),
        opt: OnceLock::new(),
        tool: OnceLock::new(),
    })
}

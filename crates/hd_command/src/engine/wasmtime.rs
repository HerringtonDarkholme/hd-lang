//! The wasmtime engine behind `--engine wasmtime`, built with the
//! `wasmtime` feature. `no_wasmtime.rs` has the same items for a build
//! without it; `engine.rs` picks one and holds the rest of engine
//! selection.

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
pub(crate) fn precompile_stage(wasm: &[u8], metered: bool) -> Result<Vec<u8>, String> {
    hd_run_wasmtime::precompile_stage(wasm, crate::default_jobs(), metered)
}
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

/// The ported stages of `HD_SELFHOST` (`crate::selfhost`), each loaded
/// and linked once for the process.
struct Stages {
    syntax: Option<stage::SyntaxStage>,
    emit: Option<stage::EmitStage>,
    front: Option<stage::front::FrontStage>,
    check: Option<stage::front::FrontStage>,
    opt: Option<stage::front::FrontStage>,
    /// The one program of a tool, when it runs one.
    tool: Option<(hd_stages::Program, stage::front::FrontStage)>,
}

impl hd_driver::selfhost::StageRunner for Stages {
    fn syntax(
        &self,
        source: &std::sync::Arc<str>,
    ) -> Result<Option<hd_syntax::columns::Syntax>, String> {
        let Some(loaded) = &self.syntax else {
            return Err("the `syntax` stage is not loaded".to_owned());
        };
        loaded.syntax(source)
    }

    fn emit(&self, request: &std::sync::Arc<[u8]>) -> Result<Vec<u8>, String> {
        let Some(loaded) = &self.emit else {
            return Err("the `emit` stage is not loaded".to_owned());
        };
        loaded.emit(request)
    }

    fn front(&self) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let Some(loaded) = &self.front else {
            return Err("the front stage is not loaded".to_owned());
        };
        Ok(Box::new(loaded.start()?))
    }

    fn check(&self) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let Some(loaded) = &self.check else {
            return Err("the check stage is not loaded".to_owned());
        };
        Ok(Box::new(loaded.start()?))
    }

    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let Some(loaded) = &self.opt else {
            return Err("the optimizer's stage is not loaded".to_owned());
        };
        Ok(Box::new(loaded.start_with(settings)?))
    }

    fn tool(
        &self,
        program: hd_stages::Program,
    ) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
        let Some((_, loaded)) = self.tool.as_ref().filter(|(held, _)| *held == program) else {
            return Err(format!("the `{}` program is not loaded", program.name()));
        };
        Ok(Box::new(loaded.start()?))
    }
}

/// An instance of a tool's `program`, compiled from `wasm` in memory, for an
/// `hd` that cannot keep an image. cost: one native compile per command.
pub(crate) fn tool_in_memory(
    program: hd_stages::Program,
    wasm: &[u8],
) -> Result<Box<dyn hd_driver::selfhost::Front>, String> {
    let image = hd_run_wasmtime::Stage::compile(program.name(), wasm)?;
    let stage = stage::front::FrontStage::new(program.name(), image)?;
    Ok(Box::new(stage.start()?))
}

#[allow(unsafe_code)]
pub(crate) fn stage_runner(
    stages: &[(hd_stages::Program, &std::path::Path)],
) -> Result<std::sync::Arc<dyn hd_driver::selfhost::StageRunner>, String> {
    let mut loaded = Stages {
        syntax: None,
        emit: None,
        front: None,
        check: None,
        opt: None,
        tool: None,
    };
    for (stage, path) in stages {
        let _span = hd_base::trace::span("phase", || format!("selfhost {} load", stage.name()));
        let native = hd_run::artifact::Native::open(path)?;
        // SAFETY: hd built this image into its own cache directory and
        // publishes a new file for every build, never rewriting a mapped one.
        let image = unsafe { hd_run_wasmtime::Stage::load(stage.name(), &native) }?;
        match stage {
            hd_stages::Program::Syntax => {
                loaded.syntax = Some(stage::SyntaxStage::new(image)?);
            }
            hd_stages::Program::Emit => {
                loaded.emit = Some(stage::EmitStage::new(image)?);
            }
            hd_stages::Program::Front => {
                loaded.front = Some(stage::front::FrontStage::new("front", image)?);
            }
            hd_stages::Program::Check => {
                loaded.check = Some(stage::front::FrontStage::new("check", image)?);
            }
            hd_stages::Program::Opt => {
                loaded.opt = Some(stage::front::FrontStage::new("opt", image)?);
            }
            hd_stages::Program::Format
            | hd_stages::Program::Diag
            | hd_stages::Program::Lex
            | hd_stages::Program::Doc
            | hd_stages::Program::HostAbi
            | hd_stages::Program::Packages => {
                let tool = stage::front::FrontStage::new(stage.name(), image)?;
                loaded.tool = Some((*stage, tool));
            }
            hd_stages::Program::AbiModel => {
                return Err("only a test runs the `abi_model` program".to_owned());
            }
        }
    }
    Ok(std::sync::Arc::new(loaded))
}

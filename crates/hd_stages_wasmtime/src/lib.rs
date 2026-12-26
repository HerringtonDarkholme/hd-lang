//! The compiler's stages (`hd_stages`) as machine code in this process, on
//! Wasmtime ([`Stages`]): how `hd` runs them, and how the tests of
//! `hd_driver` do with its `wasmtime` feature. A stage takes jobs
//! ([`front`]) through the native provider of its package host trait,
//! which is here.
//!
//! The stage declares one root `@host` trait whose methods are, by name:
//!
//! ```text
//! ask(&mut self, request: &List[u8]) -> usize
//! answer(&mut self, into: &mut List[u8]) -> void
//! bytes(&mut self, tag: u32, column: &List[u8]) -> void
//! halves(&mut self, tag: u32, column: &List[u16]) -> void
//! words(&mut self, tag: u32, column: &List[u32]) -> void
//! ```
//!
//! A contract lists only the methods a stage calls, so the provider maps
//! each of its methods to one of these by name, once, when the stage
//! loads ([`Ops::of`]). Each list is lent to the provider for the call
//! (`module.host.package.native-references`): `answer` writes it
//! into the guest's list with one copy, and each column call copies its
//! column once, from the guest heap into the Rust stage's own vector
//! (`hd_syntax::columns::Columns::put`).
//!
//! Prior art: the component model's canonical ABI passes a `list<u8>` as
//! its address and length, and the callee's side copies it once; a lent
//! slice here is that span, checked against the guest heap and borrowed
//! for the call only, so the copy is the provider's own.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use hd_host_abi::c::{Num, Param};
use hd_host_abi::schema::{Contract, Interface, Value};
use hd_run_wasmtime::SendBindings;
use hd_run_wasmtime::native::Dispatch;

use front::{FrontStage, Running};
pub use hd_stages::Program;
use hd_stages::{Front, StageRunner};

mod front;

/// What one of the stage trait's methods does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Bytes,
    Halves,
    Words,
    Ask,
    Answer,
}

impl Op {
    /// The method `name` of the stage trait, and its parameters.
    fn named(name: &str) -> Option<(Op, Vec<Value>)> {
        let lent = |num, mutable| Value::Lent(Param::List { num, mutable });
        let tag = || Value::Int {
            bits: 32,
            signed: false,
        };
        Some(match name {
            "bytes" => (Op::Bytes, vec![tag(), lent(Num::U8, false)]),
            "halves" => (Op::Halves, vec![tag(), lent(Num::U16, false)]),
            "words" => (Op::Words, vec![tag(), lent(Num::U32, false)]),
            "ask" => (Op::Ask, vec![lent(Num::U8, false)]),
            "answer" => (Op::Answer, vec![lent(Num::U8, true)]),
            _ => return None,
        })
    }
}

/// The stage's root trait, as its contract has it, and what each of its
/// methods does, by method index. Made once per stage, when it loads;
/// cost: O(the contract).
struct Ops {
    /// The contract, identity and import module an instance's
    /// registration names, each kept for the process, as the loaded stage is: one
    /// allocation each per stage.
    contract: &'static [u8],
    identity: &'static str,
    module: &'static str,
    /// Each method's op, by index.
    methods: Vec<Op>,
}

impl Ops {
    /// The ops of `contract`'s one root trait, or why the stage cannot be
    /// served: no root trait or more than one, a handle trait, or a
    /// method this provider does not know.
    fn of(name: &str, contract: Option<&Contract>) -> Result<Ops, String> {
        let interfaces = contract.map_or(&[][..], |c| &c.interfaces[..]);
        let [root]: &[Interface] = interfaces else {
            return Err(format!(
                "the `{name}` stage declares {} package host traits; it takes one, the compiler's",
                interfaces.len()
            ));
        };
        if root.handle {
            return Err(format!(
                "the `{name}` stage's host trait is a handle trait; the compiler's is a root trait"
            ));
        }
        let mut methods = Vec::with_capacity(root.methods.len());
        for m in &root.methods {
            let Some((op, params)) = Op::named(&m.member) else {
                return Err(format!(
                    "the `{name}` stage's host trait has method `{}`, which the compiler does not provide",
                    m.member
                ));
            };
            let result = match op {
                Op::Ask => matches!(m.result, Value::Int { signed: false, .. }),
                _ => m.result == Value::Void,
            };
            if !result || m.suspends || !m.params.iter().map(|p| &p.value).eq(&params) {
                return Err(format!(
                    "the `{name}` stage's host method `{}` differs from the compiler's",
                    m.member
                ));
            }
            methods.push(op);
        }
        let encoded = contract.map_or_else(Vec::new, Contract::encode);
        Ok(Ops {
            contract: Box::leak(encoded.into_boxed_slice()),
            identity: Box::leak(root.identity.to_string().into_boxed_str()),
            module: Box::leak(root.module.clone().into_boxed_str()),
            methods,
        })
    }

    /// The op of method `method`.
    fn op(&self, method: usize) -> Option<Op> {
        self.methods.get(method).copied()
    }

    /// An instance's registration: `provider` serves the stage's trait
    /// through `dispatch`.
    fn bindings<P: Send + 'static>(&self, provider: P, dispatch: Dispatch) -> SendBindings {
        SendBindings::new(
            self.contract,
            (self.identity, self.module),
            provider,
            dispatch,
        )
    }
}

/// Gives the file of a program's image ([`hd_run::artifact::Native`]), made
/// now when there is none.
pub type File = Box<dyn Fn() -> Result<PathBuf, String> + Send + Sync>;

/// What a program runs from.
pub struct Image {
    pub program: Program,
    pub file: File,
    /// Whether its module is the one in this `hd`, which may have it as
    /// machine code too. That of a stage which `HD_SELFHOST` builds is not.
    pub held: bool,
}

/// Whether this `hd` holds `program` as its own machine code (`hd_native`), so
/// that it reads no image of it.
#[must_use]
pub fn holds(program: Program) -> bool {
    #[cfg(feature = "native")]
    return hd_native::holds(program);
    #[cfg(not(feature = "native"))]
    {
        let _ = program;
        false
    }
}

/// Writes the image of each of `programs` to the folder `dir`, where an `hd`
/// finds it (`crates/hd_command/src/selfhost.rs`), and gives the files. One
/// that is there whole stays. `jobs` threads compile.
///
/// # Errors
/// Why an image cannot be made or written.
///
/// cost: a native compile of each module, about 5 CPU seconds for those that
/// no `hd` has as its own code.
pub fn write_images(
    dir: &Path,
    programs: impl IntoIterator<Item = Program>,
    jobs: usize,
) -> Result<Vec<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    let engine = hd_run_wasmtime::stage_key(false)?;
    let mut files = Vec::new();
    for program in programs {
        let name = program.name();
        let module = (program.embedded()).ok_or_else(|| format!("this hd has no `{name}`"))?;
        let (key, file) = program.image(engine, module);
        let path = dir.join(&file);
        if !hd_run::artifact::Native::open(&path).is_ok_and(|image| image.key == key) {
            let native = hd_run_wasmtime::precompile_stage(module, jobs, false)?;
            let image = hd_run::artifact::encode(native, module, key)?;
            // Under its name only when it is whole.
            let new = dir.join(format!(".{file}.{}", std::process::id()));
            let written = std::fs::write(&new, image).and_then(|()| std::fs::rename(&new, &path));
            if let Err(why) = written {
                let _ = std::fs::remove_file(&new);
                return Err(failed(why));
            }
        }
        files.push(path);
    }
    Ok(files)
}

/// The stages' programs, each loaded and linked once for the process, by its
/// first call: a command that links nothing takes no time for the code stage.
pub struct Stages {
    images: Vec<Image>,
    unusable: fn(&str),
    /// Held while a program loads, so two threads do not both make its image.
    loading: Mutex<()>,
    code: OnceLock<FrontStage>,
    front: OnceLock<FrontStage>,
    opt: OnceLock<FrontStage>,
    /// The one program of a tool, when it runs one.
    tool: OnceLock<FrontStage>,
}

impl Stages {
    /// Runs the program of each file. `unusable` hears why one's image cannot
    /// be made or loaded.
    #[must_use]
    pub fn new(images: Vec<Image>, unusable: fn(&str)) -> Stages {
        Stages {
            images,
            unusable,
            loading: Mutex::new(()),
            code: OnceLock::new(),
            front: OnceLock::new(),
            opt: OnceLock::new(),
            tool: OnceLock::new(),
        }
    }

    /// The stages that every build of `hd` holds. Each keeps its image in the
    /// folder `dir`, which the processes of a checkout's tests share.
    #[must_use]
    pub fn kept_in(dir: &'static Path) -> Stages {
        let modules = [
            (Program::Front, hd_stages::FRONT),
            (Program::Opt, hd_stages::OPT),
            (Program::Code, hd_stages::CODE),
        ];
        let images = modules.map(|(program, module)| {
            let file = move || hd_run_wasmtime::kept_stage(dir, program.name(), module);
            Image {
                program,
                file: Box::new(file),
                held: true,
            }
        });
        Stages::new(images.into(), |_| ())
    }

    fn image(&self, program: Program) -> Option<&Image> {
        self.images.iter().find(|image| image.program == program)
    }

    /// What `held` holds, made of `program`'s image by the first call.
    /// cost: one mapping of the image, and its native compile where the cache
    /// has none, once per process.
    fn loaded<'a, T>(
        &self,
        held: &'a OnceLock<T>,
        program: Program,
        make: impl FnOnce(&'static str, hd_run_wasmtime::Stage) -> Result<T, String>,
    ) -> Result<&'a T, String> {
        if let Some(loaded) = held.get() {
            return Ok(loaded);
        }
        let _one = (self.loading.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(loaded) = held.get() {
            return Ok(loaded);
        }
        let name = program.name();
        let Some(image) = self.image(program) else {
            return Err(format!("the `{name}` program is not loaded"));
        };
        let program = (image.file)()
            .and_then(|path| load(name, &path))
            .and_then(|image| make(name, image))
            // A cache that takes no file is no bug of the compiler.
            .inspect_err(|why| (self.unusable)(why))?;
        Ok(held.get_or_init(|| program))
    }
}

#[allow(unsafe_code)]
fn load(name: &str, path: &Path) -> Result<hd_run_wasmtime::Stage, String> {
    let _span = hd_base::trace::span("phase", || format!("selfhost {name} load"));
    let native = hd_run::artifact::Native::open(path)?;
    // SAFETY: hd built this image into its own cache directory, or its release
    // did into its installation, or into a
    // folder this process made that only its user can open, or a test into
    // its checkout's `target`. Each publishes a new file for every build and
    // never rewrites a mapped one.
    unsafe { hd_run_wasmtime::Stage::load(name, &native) }
}

impl Stages {
    /// An instance of `program`, which waits for its first job: the machine
    /// code of the module that this `hd` holds, or else the module's image.
    fn start(&self, held: &OnceLock<FrontStage>, program: Program) -> Result<Running, String> {
        self.image(program)
            .filter(|image| image.held)
            .and_then(|image| front::native(image.program))
            .unwrap_or_else(|| self.loaded(held, program, FrontStage::new)?.start())
    }
}

impl StageRunner for Stages {
    fn code(&self) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(self.start(&self.code, Program::Code)?))
    }

    fn front(&self) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(self.start(&self.front, Program::Front)?))
    }

    fn opt(&self, settings: Vec<u8>) -> Result<Box<dyn Front>, String> {
        let running = self.start(&self.opt, Program::Opt)?;
        Ok(Box::new(running.set(settings)?))
    }

    fn tool(&self, program: Program) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(self.start(&self.tool, program)?))
    }
}

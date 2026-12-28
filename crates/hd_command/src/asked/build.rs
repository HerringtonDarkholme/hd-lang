//! The jobs of `asked.rs` that load packages and compile programs, for
//! `hd build` and `hd run`. A package and a module stay here, by number, until
//! the command ends: a module goes to a file or to an engine, and the program
//! `hd` needs only what it says of itself.
//!
//! cost: a module's bytes go to its file, never through the program.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;
use hd_driver::{BuildProfile, Goal, HostTargets, OptLevel, WasmFeatures};
use hd_run::artifact::{Maker, Native};
use sha2::{Digest as _, Sha256};

use super::{cache, put_text, text, whole};
use crate::disk::{Contents, Program};
use crate::engine::EngineKind;
use crate::{Pipeline, built, disk, engine};

/// A module, or a native image with its metadata.
pub(crate) struct Module {
    /// The module, or of an image the sections that say what it is.
    pub(crate) wasm: Vec<u8>,
    pub(crate) native: Option<Native>,
    /// The key that its native image gets.
    key: Hash128,
}

impl Module {
    pub(crate) fn wasm(wasm: Vec<u8>) -> Module {
        Module {
            wasm,
            native: None,
            key: Hash128(0),
        }
    }

    pub(crate) fn native(native: Native) -> Module {
        Module {
            wasm: native.metadata.clone(),
            key: native.key,
            native: Some(native),
        }
    }
}

/// What this command has loaded and compiled.
pub(super) struct Kept {
    programs: Vec<Option<Arc<Program>>>,
    modules: Vec<Option<Module>>,
}

pub(super) fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        programs: Vec::new(),
        modules: Vec::new(),
    });
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn number(r: &mut Reader<'_>) -> usize {
    usize::try_from(r.u64()).unwrap_or(usize::MAX)
}

impl Kept {
    pub(super) fn program(&self, at: usize) -> Result<Arc<Program>, String> {
        let program = self.programs.get(at).cloned().flatten();
        program.ok_or_else(|| format!("there is no program {at}"))
    }

    /// Takes the program `at`, whose number then names nothing.
    pub(super) fn take_program(&mut self, at: usize) -> Result<Program, String> {
        let program = self.programs.get_mut(at).and_then(Option::take);
        let program = program.ok_or_else(|| format!("there is no program {at}"))?;
        Ok(Arc::unwrap_or_clone(program))
    }

    pub(super) fn keep(&mut self, program: Program) -> u64 {
        self.programs.push(Some(Arc::new(program)));
        self.programs.len() as u64 - 1
    }

    pub(super) fn add(&mut self, module: Module) -> u64 {
        self.modules.push(Some(module));
        self.modules.len() as u64 - 1
    }

    /// Takes the module `at`, whose number then names nothing.
    pub(super) fn take(&mut self, at: usize) -> Result<Module, String> {
        let module = self.modules.get_mut(at).and_then(Option::take);
        module.ok_or_else(|| format!("there is no module {at}"))
    }
}

/// The packages that the program has loaded.
pub(super) fn programs(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    super::set_jobs(r);
    let loaded = serde_json::from_str(r.str()).map_err(|e| e.to_string())?;
    let contents = Contents::read(r);
    whole(r)?;
    let mut out = Writer::default();
    let programs = disk::programs(loaded, Some(&contents))?;
    out.len_of(&programs);
    for program in programs {
        match program {
            Ok(program) => {
                out.u8(0);
                out.u64(kept().keep(program));
            }
            Err(why) => {
                out.u8(1);
                out.str(&why);
            }
        }
    }
    Ok(out.bytes)
}

/// A file that is a program of its own, or the text of one that no file has.
pub(super) fn single(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    super::set_jobs(r);
    let target = super::target(r.str())?;
    let (path, bytes, package) = (text(r), r.blob(), r.str());
    whole(r)?;
    let mut program = match path {
        Some(path) => disk::load_alone(Path::new(path), bytes, package)?,
        None => disk::load_text(bytes, package)?,
    };
    program.target = target;
    let mut out = Writer::default();
    out.u64(kept().keep(program));
    Ok(out.bytes)
}

/// The engine that `put_engine` of `selfhost/src/command/compile.hd` writes.
pub(crate) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    match r.u8() {
        0 => Ok(EngineKind::Node),
        1 => Ok(EngineKind::Wasmtime),
        2 => Ok(EngineKind::Native),
        _ => Err("a malformed engine".to_owned()),
    }
}

/// The settings of a build, which `put_settings` of
/// `selfhost/src/command/compile.hd` writes.
fn settings(r: &mut Reader<'_>) -> Result<(BuildProfile, Pipeline, EngineKind), String> {
    let profile = if r.u8() == 1 {
        BuildProfile::Checked
    } else {
        BuildProfile::Release
    };
    let optimized = r.u8() == 1;
    let tuned = engine(r)?;
    let features = match r.u8() {
        // Those of the engine.
        0 => None,
        // Those that every engine has.
        1 => Some(HostTargets::fixed(WasmFeatures::default())),
        // Those of the engine for each kind of package host contract.
        2 => {
            let mut of = || engine(r).map(|e| WasmFeatures::for_target(e.target()));
            Some(HostTargets {
                default: of()?,
                native: of()?,
                external: of()?,
            })
        }
        _ => return Err("malformed features".to_owned()),
    };
    let pipeline = Pipeline {
        features,
        ..Pipeline::of(tuned, optimized)
    };
    Ok((profile, pipeline, tuned))
}

/// The module of one program: what its build says, and what it is.
pub(super) fn module(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let (program, entry) = (number(r), text(r));
    let (profile, pipeline, tuned) = settings(r)?;
    let settings = (profile, pipeline);
    let c_tables = r.u8() == 1;
    // A native image: whether with epoch checks, and one that is there.
    let native = (r.u8() == 1).then(|| r.u8() == 1);
    let image = text(r).map(PathBuf::from);
    let place = cache::maybe(r);
    whole(r)?;
    let program = kept().program(program)?;
    let mut program = Program::clone(&program);
    if let Some(entry) = entry {
        program = program.with_entry(entry);
        program.only_program(entry);
    }
    program.c_tables = c_tables;
    // The key of the image: the module's, and the native compiler's settings.
    let key = match native.zip(place) {
        Some((epochs, place)) => {
            let mut key = hd_base::StableHasher::new("native-image");
            key.hash(place.key());
            key.hash(engine::native_key(tuned, epochs)?);
            Some(key.finish())
        }
        None => None,
    };
    let there = image
        .zip(key)
        .and_then(|(path, key)| Native::open(&path).ok().filter(|image| image.key == key));
    let mut out = Writer::default();
    if let Some(there) = there {
        out.bytes.extend(encode(&[]));
        out.u8(1);
        describe(&mut out, Module::native(there), None, None);
        return Ok(out.bytes);
    }
    let store = crate::last_store();
    let (diags, artifact) = built::artifact(&program, settings, place, &store)?;
    out.bytes.extend(encode(&diags));
    out.u8(artifact.is_some().into());
    if let Some(built::Artifact {
        wasm,
        text,
        c_tables,
    }) = artifact
    {
        // An image is taken again only when its build reported nothing.
        let key = key.filter(|_| diags.is_empty());
        let module = Module {
            key: key.unwrap_or(Hash128(0)),
            ..Module::wasm(wasm)
        };
        describe(&mut out, module, text.as_deref(), c_tables);
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

/// The engine that `module` is an image for, or 0, as `read_maker` of
/// `selfhost/src/command/compile.hd` reads it.
fn put_maker(out: &mut Writer, module: &Module) {
    out.u8(match module.native.as_ref().map(|image| image.maker) {
        None => 0,
        Some(Maker::Wasmtime) => 1,
        Some(Maker::Hd) => 2,
    });
}

/// Keeps `module` and says its number, the engine it is an image for, and what
/// it says of itself.
fn describe(out: &mut Writer, module: Module, text: Option<&str>, c_tables: Option<Vec<u8>>) {
    put_maker(out, &module);
    put_said(out, &module.wasm);
    put_text(out, text);
    put_c_tables(out, c_tables);
    out.u64(kept().add(module));
}

/// What `wasm` says of itself, in the sections that `read_said` of
/// `selfhost/src/command/compile.hd` reads, or why it has none.
///
/// cost: those sections, once.
pub(crate) fn put_said(out: &mut Writer, wasm: &[u8]) {
    use hd_host_abi::{c, schema};
    let named = [schema::SECTION, schema::BUILD_SECTION, c::SECTION];
    // Its imports and its exports.
    let sections = hd_run::sections_of(wasm, &[2, 7], &named);
    out.u8(sections.is_ok().into());
    match sections {
        Ok(sections) => put_sections(out, &sections),
        Err(why) => out.str(&why),
    }
}

/// Sections as `read_section` of `selfhost/src/host_abi/sections.hd` reads
/// each.
pub(crate) fn put_sections<B: AsRef<[u8]>>(out: &mut Writer, sections: &[(u8, B)]) {
    out.len_of(sections);
    for (id, body) in sections {
        out.u8(*id);
        out.blob(body.as_ref());
    }
}

fn put_c_tables(out: &mut Writer, c_tables: Option<Vec<u8>>) {
    out.u8(c_tables.is_some().into());
    if let Some(c_tables) = c_tables {
        out.blob(&c_tables);
    }
}

/// The check of a package with no executable, or for its C-bound traits.
pub(super) fn package(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let program = number(r);
    let c_tables = r.u8() == 1;
    whole(r)?;
    let program = kept().program(program)?;
    let mut program = Program::clone(&program);
    program.only_program("");
    program.c_tables = c_tables;
    let store = crate::last_store();
    let settings = (
        BuildProfile::Checked,
        Pipeline {
            target: hd_driver::EngineTarget::default(),
            level: OptLevel::Dev,
            features: None,
        },
    );
    let (diags, checked) = crate::output_of(&program, &Goal::Analyze, settings, &store);
    let mut out = Writer {
        bytes: encode(&diags),
    };
    let tables = checked.filter(|_| c_tables).map(|out| out.c_tables);
    put_c_tables(&mut out, tables);
    crate::publish_last(store);
    Ok(out.bytes)
}

/// Writes a module to a file.
pub(super) fn write(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let module = number(r);
    let path = r.str();
    whole(r)?;
    let kept = kept();
    let module = kept.modules.get(module).and_then(Option::as_ref);
    let module = module.ok_or("there is no such module")?;
    std::fs::write(path, &module.wasm).map_err(|e| format!("{path}: {e}"))?;
    Ok(Vec::new())
}

/// Compiles a module to a native image at a path, with the machine code of
/// the image that is there where it still fits; the module's number then
/// names the image.
pub(super) fn native(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, engine, epochs) = (number(r), engine(r)?, r.u8() == 1);
    let path = PathBuf::from(r.str());
    whole(r)?;
    let module = kept().take(at)?;
    // The pack of this output's last build, wherever it was run from.
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let maker = match engine {
        EngineKind::Native => Maker::Hd,
        _ => Maker::Wasmtime,
    };
    let bytes = engine::precompile_reusing(engine, &module.wasm, artifact, epochs)
        .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key, maker))?;
    crate::publish(&path, &bytes)?;
    let native = Native::open(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// The module or image that a file has (Prebuilt Modules, `cli.wasm.*`):
/// what it says of itself, or why it cannot be read. The program judges that.
pub(super) fn prebuilt(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let path = PathBuf::from(r.str());
    let image = r.u8() == 1;
    whole(r)?;
    let module = if image {
        Native::open(&path).map(Module::native)
    } else {
        std::fs::read(&path)
            .map(Module::wasm)
            .map_err(|e| e.to_string())
    };
    let mut out = Writer::default();
    out.u8(module.is_ok().into());
    match module {
        Ok(module) => {
            put_maker(&mut out, &module);
            put_said(&mut out, &module.wasm);
            out.u64(kept().add(module));
        }
        Err(why) => out.str(&why),
    }
    Ok(out.bytes)
}

/// The real path of each path, as far as it exists
/// (`cli.cap.scope.path.resolved`).
///
/// cost: one resolution for each path.
pub(super) fn paths(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let paths: Vec<_> = (0..r.count()).map(|_| Path::new(r.str())).collect();
    whole(r)?;
    let mut out = Writer::default();
    out.len_of(&paths);
    for path in paths {
        out.str(&hd_run::resolve_path(path).to_string_lossy());
    }
    Ok(out.bytes)
}

/// The SHA256 of a file, which is read a piece at a time.
pub(super) fn digest(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let path = r.str();
    whole(r)?;
    let failed = |e: std::io::Error| format!("{path}: {e}");
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let (mut digest, mut buffer) = (Sha256::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut buffer).map_err(failed)? {
            0 => break,
            n => digest.update(&buffer[..n]),
        }
    }
    let mut out = Writer::default();
    out.str(&format!("{:x}", digest.finalize()));
    Ok(out.bytes)
}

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
use hd_driver::{BuildProfile, Goal, HostTargets, OptLevel, ResultKey, WasmFeatures};
use hd_host_abi::c::Table;
use hd_project::Grant;
use hd_run::artifact::Native;
use sha2::{Digest as _, Sha256};

use super::{put_text, text, whole};
use crate::disk::{Contents, Program};
use crate::doc_include::Trace;
use crate::engine::{Choice, EngineKind};
use crate::{Pipeline, built, disk, engine, kept as keep};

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

    fn keep(&mut self, program: Program) -> u64 {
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
    super::settings(r).set()?;
    let loaded = serde_json::from_str(r.str()).map_err(|e| e.to_string())?;
    let tables: Vec<_> = (0..r.count()).map(|_| (r.hash(), r.blob())).collect();
    let contents = Contents::read(r);
    whole(r)?;
    let mut out = Writer::default();
    let programs = disk::programs(loaded, Some(&contents))?;
    if !tables.is_empty() {
        let store = hd_cache::DeferredStore::new(crate::disk_store());
        for (key, table) in tables {
            table_key(key)?.write(&store, TABLE, table);
        }
        crate::publish_later(store);
    }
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

/// What the program keeps under each key: the tables that say what the files
/// of a directory hold (`selfhost/src/command/contents.hd`).
pub(super) fn tables(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let keys: Vec<_> = (0..r.count()).map(|_| r.hash()).collect();
    whole(r)?;
    crate::publish_all();
    let store = crate::disk_store();
    let mut out = Writer::default();
    out.len_of(&keys);
    for key in keys {
        let table = table_key(key)?.read(&store, TABLE);
        out.u8(table.is_some().into());
        if let Some(table) = table {
            out.blob(&table);
        }
    }
    Ok(out.bytes)
}

const TABLE: Hash128 = Hash128(0x5354_414d_5053);

/// The key of a table, which no `--target` changes.
fn table_key(key: Hash128) -> Result<ResultKey, String> {
    let std = crate::stdlib::library()?;
    Ok(ResultKey::new(std, hd_driver::WasmTarget::Wasm32, key))
}

/// A file that is a program of its own, or the text of one that no file has.
pub(super) fn single(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    super::settings(r).set()?;
    let (path, bytes, found) = (text(r), r.blob(), r.str());
    whole(r)?;
    let inputs = hd_base::hash128(found.as_bytes());
    let found = serde_json::from_str(found).map_err(|e| e.to_string())?;
    let program = match path {
        Some(path) => disk::load_alone(Path::new(path), bytes, found, inputs)?,
        None => disk::load_text(bytes, found, inputs)?,
    };
    let mut out = Writer::default();
    out.u64(kept().keep(program));
    Ok(out.bytes)
}

fn engine_of(tag: u8) -> Result<EngineKind, String> {
    match tag {
        0 => Ok(EngineKind::Node),
        1 => Ok(EngineKind::Wasmtime),
        _ => Err("a malformed engine".to_owned()),
    }
}

pub(super) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    engine_of(r.u8())
}

/// The build of a module: for which engine, and with which Wasm features.
fn settings(r: &mut Reader<'_>) -> Result<(BuildProfile, Pipeline), String> {
    let release = r.u8() == 1;
    let engine = engine(r)?;
    let features = match r.u8() {
        // Those of the engine.
        0 => None,
        // Those that every engine has.
        1 => Some(HostTargets::fixed(WasmFeatures::default())),
        // Those of the engine that will run it, by its host traits.
        2 => {
            let choice = Choice {
                kind: engine,
                named: false,
            };
            Pipeline::for_run(choice, release).features
        }
        _ => return Err("malformed features".to_owned()),
    };
    let pipeline = Pipeline {
        features,
        ..Pipeline::of(engine, release)
    };
    Ok((crate::profile_of(release), pipeline))
}

/// The module of one program: what its build says, and what it is.
pub(super) fn module(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let (program, entry) = (number(r), text(r));
    let settings = settings(r)?;
    let c_tables = r.u8() == 1;
    // A native image: whether with epoch checks, and one that is there.
    let native = (r.u8() == 1).then(|| r.u8() == 1);
    let image = text(r).map(PathBuf::from);
    whole(r)?;
    // The build before may have entries that this one reads.
    crate::join_publishing();
    let program = kept().program(program)?;
    let mut program = Program::clone(&program);
    if let Some(entry) = entry {
        program = program.with_entry(entry);
        program.only_program(entry);
    }
    program.c_tables = c_tables;
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let tag = match native {
        Some(epochs) => Some(format!(
            "cli-native-output-v1:{:032x}",
            engine::native_key(epochs)?.0
        )),
        None => None,
    };
    let input_key = || {
        let tag = tag.as_ref()?;
        built::image_key(&program, settings, tag)
    };
    let key = input_key();
    let there = image
        .zip(key)
        .and_then(|(path, key)| Native::open(&path).ok().filter(|image| image.key == key));
    let mut out = Writer::default();
    if let Some(there) = there {
        out.bytes.extend(encode(&program.problems));
        out.u8(1);
        describe(&mut out, Module::native(there), None, None)?;
        return Ok(out.bytes);
    }
    let (diags, artifact) = built::artifact(&program, settings, &store)?;
    out.bytes.extend(encode(&diags));
    out.u8(artifact.is_some().into());
    if let Some(built::Artifact {
        wasm,
        text,
        c_tables,
    }) = artifact
    {
        // An image is taken again only when its build reported nothing.
        let key = key.or_else(input_key).filter(|_| diags.is_empty());
        let module = Module {
            key: key.unwrap_or(Hash128(0)),
            ..Module::wasm(wasm)
        };
        describe(&mut out, module, text.as_deref(), c_tables)?;
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

/// Keeps `module` and says its number, and what it says of itself.
fn describe(
    out: &mut Writer,
    module: Module,
    text: Option<&str>,
    c_tables: Option<Vec<(String, String, Table)>>,
) -> Result<(), String> {
    said_of(out, &module)?;
    put_text(out, text);
    put_c_tables(out, c_tables);
    out.u64(kept().add(module));
    Ok(())
}

/// Whether it is an image, the std host traits it needs, and the sections of
/// its package host traits.
fn said_of(out: &mut Writer, module: &Module) -> Result<(), String> {
    let imports =
        hd_run::module_imports(&module.wasm).map_err(|e| format!("the built module: {e}"))?;
    let metadata = hd_host_abi::schema::module_metadata(&module.wasm)
        .map_err(|e| format!("the built host contract: {e}"))?;
    out.u8(module.native.is_some().into());
    let needs = hd_run::needs(&imports);
    out.len_of(&needs);
    for need in needs {
        out.str(need);
    }
    let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
    out.blob(&contract.map_or_else(Vec::new, |c| c.encode()));
    out.blob(&hd_host_abi::c::encode(&metadata.c_tables));
    Ok(())
}

fn put_c_tables(out: &mut Writer, c_tables: Option<Vec<(String, String, Table)>>) {
    out.u8(c_tables.is_some().into());
    let Some(c_tables) = c_tables else { return };
    out.len_of(&c_tables);
    let mut tables = Vec::new();
    for (path, library, table) in c_tables {
        out.str(&path);
        out.str(&library);
        tables.push(table);
    }
    out.blob(&hd_host_abi::c::encode(&tables));
}

/// The check of a package with no executable, or for its C-bound traits.
pub(super) fn package(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let program = number(r);
    let c_tables = r.u8() == 1;
    whole(r)?;
    crate::join_publishing();
    let program = kept().program(program)?;
    let mut program = Program::clone(&program);
    program.only_program("");
    program.c_tables = c_tables;
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let settings = (
        BuildProfile::Checked,
        Pipeline {
            target: hd_driver::EngineTarget::default(),
            level: OptLevel::Dev,
            features: None,
        },
    );
    // The tables are of a run.
    let key = built::key(&program, settings, "package").filter(|_| !c_tables);
    let mut tables = None;
    let report = keep::read(&program, key, &store).unwrap_or_else(|| {
        let (diags, checked) = crate::output_of(&program, &Goal::Analyze, settings, &store);
        tables = checked.filter(|_| c_tables).map(|out| out.c_tables);
        let report = encode(&diags);
        if diags.iter().all(|d| d.code.is_some() || !d.is_error()) {
            keep::write(&program, key, &store, Some(&Trace::default()), &report);
        }
        report
    });
    let mut out = Writer { bytes: report };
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
    let (at, epochs, path) = (number(r), r.u8() == 1, PathBuf::from(r.str()));
    whole(r)?;
    let module = kept().take(at)?;
    // The pack of this output's last build, wherever it was run from.
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let bytes = engine::precompile_reusing(&module.wasm, artifact, epochs)
        .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key))?;
    crate::publish(&path, &bytes)?;
    let native = Native::open(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// The module or image that a file has (Prebuilt Modules, `cli.wasm.*`):
/// what it says of itself, or what is wrong with it. The program words that.
pub(super) fn prebuilt(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let path = PathBuf::from(r.str());
    let image = r.u8() == 1;
    whole(r)?;
    let mut out = Writer::default();
    let refused = |tag, why: &str| {
        let mut out = Writer::default();
        out.u8(tag);
        out.str(why);
        Ok(out.bytes)
    };
    let module = if image {
        Native::open(&path).map(Module::native)
    } else {
        std::fs::read(&path)
            .map(Module::wasm)
            .map_err(|e| e.to_string())
    };
    let module = match module {
        Ok(module) => module,
        Err(why) => return refused(1, &why),
    };
    let imports = match hd_run::module_imports(&module.wasm) {
        Ok(imports) => imports,
        Err(why) => return refused(2, &why),
    };
    let exports = match hd_run::module_exports(&module.wasm) {
        Ok(exports) => exports,
        Err(why) => return refused(2, &why),
    };
    let entry = ["hd.init", "hd.poll"];
    if let Some(missing) = entry.iter().find(|e| !exports.iter().any(|x| x == *e)) {
        return refused(3, missing);
    }
    let metadata = match hd_host_abi::schema::module_metadata(&module.wasm) {
        Ok(metadata) => metadata,
        Err(why) => return refused(4, why),
    };
    // One index of the contract's imports, probed once per import.
    let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
    let described = contract.as_ref().map(hd_host_abi::schema::Imports::new);
    let ordinary: Vec<_> = imports
        .into_iter()
        .filter(|(m, n)| !described.as_ref().is_some_and(|d| d.describes(m, n)))
        .collect();
    if let Some((m, n)) = hd_run::unknown_import(&ordinary) {
        return refused(5, &format!("`{m}` `{n}`"));
    }
    out.u8(0);
    let optimized = image || metadata.opt_level == OptLevel::Optimized;
    out.u8(optimized.into());
    describe(&mut out, module, None, None)?;
    Ok(out.bytes)
}

/// The C libraries that a module of a program needs, as `hd run` selects them,
/// or the refusal of one that is missing; and the grants of the program's
/// package, each path of which is the real one.
///
/// cost: one selection per package host trait. Nothing is loaded.
pub(super) fn libraries(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (program, module) = (number(r), number(r));
    whole(r)?;
    let kept = kept();
    let program = kept.program(program)?;
    let module = kept.modules.get(module).and_then(Option::as_ref);
    let module = module.ok_or("there is no such module")?;
    let metadata = hd_host_abi::schema::module_metadata(&module.wasm)
        .map_err(|e| format!("the built host contract: {e}"))?;
    let table = &program.capabilities;
    let directory = program.package_dir.as_deref().unwrap_or(Path::new(""));
    let grants = crate::caps::grants(table, directory, &[]);
    let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
    let found = crate::node::manifest_c_libraries(
        contract.as_ref(),
        &metadata.c_tables,
        Some(&program),
        &grants,
    );
    let mut out = Writer::default();
    let (refusal, found) = match found {
        Ok(found) => (None, found),
        Err(refusal) => (Some(refusal.diag()), Vec::new()),
    };
    out.bytes.extend(encode(refusal.as_slice()));
    out.len_of(&found);
    for library in &found {
        out.str(&library.module);
        out.str(&library.name);
        out.str(&library.package);
        out.str(&library.triple);
        out.str(&library.path.to_string_lossy());
    }
    out.len_of(table);
    for (key, grant) in table {
        out.str(key);
        match grant {
            Grant::All => out.u8(0),
            Grant::Deny => out.u8(1),
            Grant::Scopes(written) => {
                let entries = match grants.limit(key) {
                    Some(hd_run::Limit::Entries(entries)) => entries,
                    _ => written,
                };
                out.u8(2);
                out.len_of(entries);
                for entry in entries {
                    out.str(entry);
                }
            }
        }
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

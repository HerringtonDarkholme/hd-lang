//! Program/module store and compilation jobs for `hd build` and `hd run`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::diagnostics::{Diag, encode};
use hd_driver::{BuildProfile, CachePlace, Goal, HostTargets, OptLevel, WasmFeatures};
use hd_run::artifact::{Maker, Native};

use super::{cache_put, flag, maybe_place, number, put_text, text, whole};
use crate::disk::Program;
use crate::engine::EngineKind;
use crate::{Pipeline, disk, engine};

pub(crate) struct Module {
    pub(crate) wasm: Vec<u8>,
    pub(crate) native: Option<Native>,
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

pub(super) struct Kept {
    programs: Vec<Option<Arc<Program>>>,
    modules: Vec<Option<Module>>,
}

pub(super) fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        programs: Vec::new(),
        modules: Vec::new(),
    });
    crate::lock(&KEPT)
}

impl Kept {
    pub(super) fn program(&self, at: usize) -> Result<Arc<Program>, String> {
        self.programs
            .get(at)
            .cloned()
            .flatten()
            .ok_or_else(|| format!("there is no program {at}"))
    }

    pub(super) fn take_program(&mut self, at: usize) -> Result<Program, String> {
        let p = self
            .programs
            .get_mut(at)
            .and_then(Option::take)
            .ok_or_else(|| format!("there is no program {at}"))?;
        Ok(Arc::unwrap_or_clone(p))
    }

    fn keep(&mut self, program: Program) -> u64 {
        self.programs.push(Some(Arc::new(program)));
        self.programs.len() as u64 - 1
    }

    fn add(&mut self, module: Module) -> u64 {
        self.modules.push(Some(module));
        self.modules.len() as u64 - 1
    }

    pub(super) fn take(&mut self, at: usize) -> Result<Module, String> {
        self.modules
            .get_mut(at)
            .and_then(Option::take)
            .ok_or_else(|| format!("there is no module {at}"))
    }
}

/// Whether `HD_WAT` asks `hd build` to emit `NAME.wat` beside each module.
pub(crate) fn writes_text() -> bool {
    std::env::var_os("HD_WAT").is_some()
}

pub(crate) struct Artifact {
    pub(crate) wasm: Vec<u8>,
    pub(crate) text: Option<String>,
    pub(crate) c_tables: Option<Vec<u8>>,
}

/// Builds (or retrieves from `store` at `place`) a standalone program module
/// with its positions section embedded.
pub(crate) fn artifact(
    program: &Program,
    settings: (BuildProfile, Pipeline),
    place: Option<CachePlace>,
    store: &dyn CacheStore,
) -> Result<(Vec<Diag>, Option<Artifact>), String> {
    if let Some(wasm) = place.and_then(|p| p.read(store)) {
        return Ok((
            Vec::new(),
            Some(Artifact {
                wasm,
                text: None,
                c_tables: None,
            }),
        ));
    }
    let goal = Goal::Program {
        entry: program.entry.clone(),
    };
    let (diags, out) = crate::output_of(program, &goal, settings, store);
    let Some(out) = out else {
        return Ok((diags, None));
    };
    let positions = out.positions(&mut hd_driver::PositionPool::default());
    let mut wasm = out.wasm.ok_or("no Wasm produced")?;
    let text = if out.instruction_origins.is_empty() {
        None
    } else {
        let names: Vec<_> = out
            .instruction_origins
            .iter()
            .map(|f| (f.index, f.name.as_str()))
            .collect();
        let mut module = wasm.clone();
        crate::selfhost::name_functions(&mut module, &["name"], &names)
            .and_then(|()| wasmprinter::print_bytes(module).map_err(|e| e.to_string()))
            .map_err(|e| format!("HD_WAT: {e}"))
            .map(Some)?
    };
    let native_profile = hd_run::NativeProfiler::from_env().is_some();
    let section = {
        let _span = hd_base::trace::span("phase", || "positions section".to_owned());
        positions.section(&wasm, &|file| program.sources.display(file))?
    };
    hd_run::cut_section(&mut wasm, "hd.inlined");
    if native_profile {
        wasm.extend(section);
        crate::selfhost::name_functions(&mut wasm, &crate::selfhost::FUNCTION_NAMES, &[])?;
        hd_run::cut_section(&mut wasm, "hd.names");
    } else {
        hd_run::cut_section(&mut wasm, "hd.names");
        wasm.extend(section);
    }
    if diags.is_empty() {
        cache_put(place, program, store, &wasm);
    }
    Ok((
        diags,
        Some(Artifact {
            wasm,
            text,
            c_tables: program.c_tables.then_some(out.c_tables),
        }),
    ))
}

pub(super) fn programs(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    super::set_jobs(r);
    let programs = disk::read_programs(r)?;
    whole(r)?;
    let mut out = Writer::default();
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

pub(super) fn single(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    super::set_jobs(r);
    let target = super::target(r.str())?;
    let (path, bytes, package) = (text(r), r.blob(), r.str());
    whole(r)?;
    let mut program = disk::load_single(path.map(Path::new), bytes, package)?;
    program.target = target;
    let mut out = Writer::default();
    out.u64(kept().keep(program));
    Ok(out.bytes)
}

pub(crate) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    match r.u8() {
        0 => Ok(EngineKind::Node),
        1 => Ok(EngineKind::Wasmtime),
        2 => Ok(EngineKind::Native),
        _ => Err("a malformed engine".to_owned()),
    }
}

fn settings(r: &mut Reader<'_>) -> Result<(BuildProfile, Pipeline, EngineKind), String> {
    let profile = if flag(r) {
        BuildProfile::Checked
    } else {
        BuildProfile::Release
    };
    let optimized = flag(r);
    let tuned = engine(r)?;
    let features = match r.u8() {
        0 => None,
        1 => Some(HostTargets::fixed(WasmFeatures::default())),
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
    Ok((
        profile,
        Pipeline {
            features,
            ..Pipeline::of(tuned, optimized)
        },
        tuned,
    ))
}

pub(super) fn module(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let (program, entry) = (number(r), text(r));
    let (profile, pipeline, tuned) = settings(r)?;
    let c_tables = flag(r);
    let native = flag(r).then(|| flag(r));
    let image = text(r).map(PathBuf::from);
    let place = maybe_place(r);
    whole(r)?;
    let mut program = Arc::unwrap_or_clone(kept().program(program)?);
    if let Some(entry) = entry {
        program = program.with_entry(entry);
        program.only_program(entry);
    }
    program.c_tables = c_tables;
    let key = match native.zip(place) {
        Some((epochs, p)) => {
            let mut h = hd_base::StableHasher::new("native-image");
            h.hash(p.key());
            h.hash(engine::native_key(tuned, epochs)?);
            Some(h.finish())
        }
        None => None,
    };
    let mut out = Writer::default();
    if let Some(there) = image
        .zip(key)
        .and_then(|(path, key)| Native::open(&path).ok().filter(|img| img.key == key))
    {
        out.bytes.extend(encode(&[]));
        out.u8(1);
        describe(&mut out, Module::native(there), None, None);
        return Ok(out.bytes);
    }
    let store = crate::last_store();
    let (diags, built) = artifact(&program, (profile, pipeline), place, &store)?;
    out.bytes.extend(encode(&diags));
    out.u8(built.is_some().into());
    if let Some(Artifact {
        wasm,
        text,
        c_tables,
    }) = built
    {
        let key = key.filter(|_| diags.is_empty()).unwrap_or(Hash128(0));
        describe(
            &mut out,
            Module {
                key,
                ..Module::wasm(wasm)
            },
            text.as_deref(),
            c_tables,
        );
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

fn put_maker(out: &mut Writer, module: &Module) {
    out.u8(match module.native.as_ref().map(|img| img.maker) {
        None => 0,
        Some(Maker::Wasmtime) => 1,
        Some(Maker::Hd) => 2,
    });
}

fn describe(out: &mut Writer, module: Module, text: Option<&str>, c_tables: Option<Vec<u8>>) {
    put_maker(out, &module);
    put_said(out, &module.wasm);
    put_text(out, text);
    put_c_tables(out, c_tables);
    out.u64(kept().add(module));
}

pub(crate) fn put_said(out: &mut Writer, wasm: &[u8]) {
    use hd_host_abi::{c, schema};
    let sections = hd_run::sections_of(
        wasm,
        &[2, 7],
        &[schema::SECTION, schema::BUILD_SECTION, c::SECTION],
    );
    out.u8(sections.is_ok().into());
    match sections {
        Ok(sections) => put_sections(out, &sections),
        Err(why) => out.str(&why),
    }
}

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

pub(super) fn package(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let (program, c_tables) = (number(&mut r), flag(&mut r));
    whole(&r)?;
    let mut program = Arc::unwrap_or_clone(kept().program(program)?);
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
    put_c_tables(&mut out, checked.filter(|_| c_tables).map(|o| o.c_tables));
    crate::publish_last(store);
    Ok(out.bytes)
}

pub(super) fn write(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (module, path) = (number(r), r.str());
    whole(r)?;
    let kept = kept();
    let module = kept
        .modules
        .get(module)
        .and_then(Option::as_ref)
        .ok_or("there is no such module")?;
    std::fs::write(path, &module.wasm).map_err(|e| format!("{path}: {e}"))?;
    Ok(Vec::new())
}

pub(super) fn native(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, engine, epochs, path) = (number(r), engine(r)?, flag(r), PathBuf::from(r.str()));
    whole(r)?;
    let module = kept().take(at)?;
    let real = path
        .parent()
        .zip(path.file_name())
        .and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let maker = if engine == EngineKind::Native {
        Maker::Hd
    } else {
        Maker::Wasmtime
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

pub(super) fn prebuilt(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (path, image) = (PathBuf::from(r.str()), flag(r));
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

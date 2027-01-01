//! The jobs of `asked.rs` that load packages and compile programs, for
//! `hd build` and `hd run`. A package and a module stay here, by number, until
//! the command ends: a module goes to a file or to an engine, and the program
//! `hd` needs only what it says of itself.
//!
//! A program's module stands alone: it carries the positions that a panic's
//! report names (`docs/compiler/back-half.md` "Positions"), so it runs the
//! same from `hd run`, from `build/` and from an installation. A build of the
//! same inputs takes the stored one (#1510).
//!
//! cost: a module's bytes go to its file, never through the program.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::diagnostics::{Diag, encode};
use hd_driver::{BuildProfile, CachePlace, Goal, HostTargets, OptLevel, WasmFeatures};
use hd_project::SourceSet as _;
#[cfg(feature = "native")]
use hd_run::artifact::Image;
use hd_run::artifact::Native;

use super::{cache_put, flag, maybe_place, number, put_text, text, whole};
use crate::disk::Program;
use crate::engine::EngineKind;
use crate::{Pipeline, disk, engine};

/// A module, or a native image with its metadata.
pub(crate) struct Module {
    /// The module's Wasm bytes, or empty when [`Self::native`] holds an open
    /// native image.
    pub(crate) wasm: Vec<u8>,
    /// Whether hd linked it, in this command.
    pub(crate) linked: bool,
    pub(crate) native: Option<Native>,
    /// The key that its native image gets.
    key: Hash128,
    /// What names the program over its edits: where its sources or its file
    /// are. None for one that a durable run or another process handed over.
    #[cfg_attr(
        not(feature = "native"),
        expect(dead_code, reason = "Node keeps its own code")
    )]
    pub(crate) program: Option<Hash128>,
}

impl Module {
    pub(crate) fn wasm(wasm: Vec<u8>) -> Module {
        Module {
            wasm,
            linked: false,
            native: None,
            key: Hash128(0),
            program: None,
        }
    }

    pub(crate) fn native(native: Native) -> Module {
        Module {
            wasm: Vec::new(),
            linked: false,
            key: native.key,
            native: Some(native),
            program: None,
        }
    }

    /// What an engine runs of it.
    #[cfg(feature = "native")]
    pub(crate) fn image(&self) -> Image<'_> {
        match &self.native {
            Some(native) => Image::Native(native),
            None if self.linked => Image::Linked(&self.wasm),
            None => Image::Wasm(&self.wasm),
        }
    }

    /// Startup metadata sections (imports, exports, host contract), without
    /// reading cold panic-position sections from disk.
    pub(crate) fn metadata(&self) -> &[u8] {
        self.native.as_ref().map_or(&self.wasm, |n| &n.metadata)
    }

    /// Complete Wasm bytes or full native metadata projection (including cold
    /// panic-position sections).
    pub(crate) fn full_metadata(&self) -> Result<Cow<'_, [u8]>, String> {
        match &self.native {
            Some(native) => native.full_metadata().map(Cow::Owned),
            None => Ok(Cow::Borrowed(&self.wasm)),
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
    crate::lock(&KEPT)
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

/// A module, with what else its build gave.
pub(crate) struct Artifact {
    pub(crate) wasm: Vec<u8>,
    /// Its text, when `HD_WAT` asks for it.
    pub(crate) text: Option<String>,
    /// The C-bound host traits of the root package, when the program asked
    /// for them (`Program::c_tables`) and the module is no stored one: each
    /// its path, its library and its table.
    pub(crate) c_tables: Option<Vec<u8>>,
}

/// Whether `hd build` writes `NAME.wat` beside each module (`HD_WAT`): its
/// text, every function by hd's own name, runtime helpers included
/// (`call $rt:retain`), one instruction per line, so `scripts/ir-audit.py DIR`
/// reads the bench programs as it reads the stage baselines (#1973). Such a
/// build records its instruction origins, which bypasses the stored artifact.
/// A native image has no Wasm, and so no text.
pub(crate) fn writes_text() -> bool {
    std::env::var_os("HD_WAT").is_some()
}

/// The text of `wasm`, with `names` for its functions.
///
/// cost: the text.
fn wat_text(mut wasm: Vec<u8>, names: &[(u32, &str)]) -> Result<String, String> {
    crate::selfhost::name_functions(&mut wasm, &["name"], names)?;
    wasmprinter::print_bytes(wasm).map_err(|e| e.to_string())
}

/// The module of `program`, kept in `store` at `place` once it is built
/// (#1510), and what its build reports; none when that has an error.
///
/// cost: with nothing changed one lookup, no per-module entry. A build that
/// writes its text (`HD_WAT`) builds, for the functions' names.
pub(crate) fn artifact(
    program: &Program,
    settings: (BuildProfile, Pipeline),
    place: Option<CachePlace>,
    store: &dyn CacheStore,
) -> Result<(Vec<Diag>, Option<Artifact>), String> {
    if let Some(wasm) = place.and_then(|place| place.read(store)) {
        let artifact = Artifact {
            wasm,
            text: None,
            c_tables: None,
        };
        return Ok((Vec::new(), Some(artifact)));
    }
    let own = WasmFeatures::for_target(settings.1.target);
    if writes_text() && settings.1.features.map_or(own, |of| of.default).native {
        return Err("HD_WAT: a native image has no Wasm; build with `--format wasm`".to_owned());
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
    // The text is the module's as built, before its names are cut, with
    // every function's name from the build's origins.
    let text = if out.instruction_origins.is_empty() {
        None
    } else {
        let origins = out.instruction_origins.iter();
        let names: Vec<_> = origins.map(|f| (f.index, f.name.as_str())).collect();
        Some(wat_text(wasm.clone(), &names).map_err(|e| format!("HD_WAT: {e}"))?)
    };
    let native_profile = hd_run::NativeProfiler::from_env().is_some();
    let span = hd_base::trace::span("phase", || "positions section".to_owned());
    let section = positions.section(&wasm, &|file| program.sources.display(file))?;
    drop(span);
    // The positions hold the frames and the names of these.
    hd_run::cut_section(&mut wasm, "hd.inlined");
    if native_profile {
        wasm.extend(section);
        crate::selfhost::name_functions(&mut wasm, &crate::selfhost::FUNCTION_NAMES, &[])?;
        hd_run::cut_section(&mut wasm, "hd.names");
    } else {
        hd_run::cut_section(&mut wasm, "hd.names");
        wasm.extend(section);
    }
    // Only a build that reported nothing: a hit reports nothing either.
    if diags.is_empty() {
        cache_put(place, program, store, &wasm);
    }
    let artifact = Artifact {
        wasm,
        text,
        c_tables: program.c_tables.then_some(out.c_tables),
    };
    Ok((diags, Some(artifact)))
}

/// The packages that the program has loaded.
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

/// A file that is a program of its own, or the text of one that no file has.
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

/// The engine that `put_engine` of `selfhost/src/command/compile.hd` writes.
pub(crate) fn engine(r: &mut Reader<'_>) -> Result<EngineKind, String> {
    match r.u8() {
        0 => Ok(EngineKind::Node),
        1 => Ok(EngineKind::Native),
        _ => Err("a malformed engine".to_owned()),
    }
}

/// The settings of a build, which `put_settings` of
/// `selfhost/src/command/compile.hd` writes.
fn settings(r: &mut Reader<'_>) -> Result<(BuildProfile, Pipeline), String> {
    let profile = if flag(r) {
        BuildProfile::Checked
    } else {
        BuildProfile::Release
    };
    let optimized = flag(r);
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
    Ok((profile, pipeline))
}

/// The module of one program: what its build says, and what it is.
pub(super) fn module(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let r = &mut r;
    let (program, entry) = (number(r), text(r));
    let settings = settings(r)?;
    let c_tables = flag(r);
    // A native image: whether with epoch checks, optional standalone config key,
    // and one that is there.
    let native = flag(r).then(|| (flag(r), flag(r).then(|| r.hash())));
    let image = text(r).map(PathBuf::from);
    let place = maybe_place(r);
    whole(r)?;
    let program = kept().program(program)?;
    let mut program = Program::clone(&program);
    if let Some(entry) = entry {
        program = program.with_entry(entry);
        program.only_program(entry);
    }
    program.c_tables = c_tables;
    // The key of the embedded or standalone native code image depends only on
    // the compiled module and engine settings so `hd run --release` can reuse
    // the code image inside `build/release/NAME[.exe]` (`cli.run.native-release`).
    // For `hd build`, `config_key` and `stub_key` are checked separately on the
    // embedded `StandaloneConfig`.
    let want_standalone = native.is_some_and(|(_, ck)| ck.is_some());
    let key = match native.zip(place) {
        Some(((epochs, _), place)) => {
            let mut key = hd_base::StableHasher::new("native-image");
            key.hash(place.key());
            key.hash(engine::in_process::native_key(epochs)?);
            Some(key.finish())
        }
        None => None,
    };
    let there: Option<(Native, Option<Hash128>)> = match image.zip(key) {
        Some((path, key)) => {
            if want_standalone {
                let want_stub = engine::in_process::standalone_key()?;
                engine::in_process::open_standalone_keys(&path)
                    .ok()
                    .filter(|(img, _, stub)| img.key == key && *stub == want_stub)
                    .map(|(img, cfg, _)| (img, Some(cfg)))
            } else {
                Native::open(&path)
                    .ok()
                    .filter(|img| img.key == key)
                    .or_else(|| {
                        engine::in_process::open_standalone(&path)
                            .ok()
                            .filter(|img| img.key == key)
                    })
                    .map(|img| (img, None))
            }
        }
        None => None,
    };
    let mut out = Writer::default();
    if let Some((there, baked_cfg)) = there {
        out.bytes.extend(encode(&[]));
        out.u8(1);
        describe(&mut out, Module::native(there), None, None, baked_cfg);
        return Ok(out.bytes);
    }
    let store = crate::last_store();
    let (diags, built) = artifact(&program, settings, place, &store)?;
    out.bytes.extend(encode(&diags));
    out.u8(built.is_some().into());
    if let Some(Artifact {
        wasm,
        text,
        c_tables,
    }) = built
    {
        // An image is taken again only when its build reported nothing.
        let key = key.filter(|_| diags.is_empty());
        let module = Module {
            key: key.unwrap_or(Hash128(0)),
            linked: true,
            program: name_of(&program, settings),
            ..Module::wasm(wasm)
        };
        describe(&mut out, module, text.as_deref(), c_tables, None);
    }
    if diags.is_empty() {
        // No report comes before the entries.
        crate::publish_behind(store);
    } else {
        crate::publish_last(store);
    }
    Ok(out.bytes)
}

/// What names a build of `program` over its edits: where its sources are, its
/// entry and its pipeline.
fn name_of(program: &Program, (profile, pipeline): (BuildProfile, Pipeline)) -> Option<Hash128> {
    let mut name = hd_base::StableHasher::new("run");
    name.hash(program.sources.identity()?);
    name.str(&program.entry);
    name.u64(u64::from(profile == BuildProfile::Release));
    name.u64(u64::from(pipeline.level == OptLevel::Dev));
    Some(name.finish())
}

/// Keeps `module` and says its number, whether it is an image, and what it
/// says of itself.
fn describe(
    out: &mut Writer,
    module: Module,
    text: Option<&str>,
    c_tables: Option<Vec<u8>>,
    config_key: Option<Hash128>,
) {
    out.u8(module.native.is_some().into());
    put_said(out, module.metadata());
    put_text(out, text);
    put_c_tables(out, c_tables);
    out.u8(config_key.is_some().into());
    if let Some(key) = config_key {
        out.hash(key);
    }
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
    let c_tables = flag(r);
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
    let (at, epochs) = (number(r), flag(r));
    let path = PathBuf::from(r.str());
    whole(r)?;
    let module = kept().take(at)?;
    // The pack of this output's last build, wherever it was run from.
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let bytes =
        engine::in_process::precompile_reusing(&module.wasm, artifact, epochs, module.linked)
            .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key))?;
    crate::publish(&path, &bytes)?;
    let native = Native::open(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// Compiles a module to a standalone native executable at `path`, embedding
/// the prebuilt `hd-runtime` stub, baked grants, C-provider libraries,
/// precomputed `cli.cap.total.refuse` message, and lazy panic line-table stage
/// (`frames`). The module's number then names the embedded image.
pub(super) fn executable(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, epochs) = (number(r), flag(r));
    let path = PathBuf::from(r.str());
    let program = r.str().to_owned();
    let config_key = r.hash();
    let grants = super::run::grants(r);
    let denied_message = text(r).map(str::to_owned);
    let c = super::run::libraries(r);
    whole(r)?;
    let module = kept().take(at)?;
    let real = path.parent().zip(path.file_name());
    let real = real.and_then(|(dir, name)| Some(hd_run::canonicalize(dir).ok()?.join(name)));
    let artifact = real.as_deref().unwrap_or(&path);
    let native_bytes =
        engine::in_process::precompile_reusing(&module.wasm, artifact, epochs, module.linked)
            .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key))?;
    let exe_bytes = engine::in_process::package_standalone(
        &native_bytes,
        program,
        grants,
        config_key,
        denied_message,
        &c,
    )?;
    hd_stages::publish_executable(&path, &exe_bytes)?;
    let native = engine::in_process::open_standalone(&path)?;
    if let Some(slot) = kept().modules.get_mut(at) {
        *slot = Some(Module::native(native));
    }
    Ok(Vec::new())
}

/// The module or image that a file has (Prebuilt Modules, `cli.wasm.*`):
/// what it says of itself, or why it cannot be read. The program judges that.
/// Opening a native image reads only its 40-byte tail and small startup
/// sections, so it runs inline; reading a raw `.wasm` file can read megabytes
/// so it runs on a worker thread.
pub(super) fn dispatch_prebuilt(r: &mut Reader<'_>) -> super::Dispatch {
    let path = PathBuf::from(r.str());
    let image = flag(r);
    if let Err(why) = whole(r) {
        return super::Dispatch::Now(Err(why));
    }
    if image {
        super::Dispatch::Now(Ok(prebuilt_open(&path, true)))
    } else {
        super::Dispatch::Later(Box::new(move || Ok(prebuilt_open(&path, false))))
    }
}

fn prebuilt_open(path: &Path, image: bool) -> Vec<u8> {
    let module = if image {
        Native::open(path).map(Module::native)
    } else {
        let program = hd_run::canonicalize(path).ok().map(|path| {
            let mut name = hd_base::StableHasher::new("file");
            name.bytes(path.as_os_str().as_encoded_bytes());
            name.finish()
        });
        std::fs::read(path)
            .map(|wasm| Module {
                program,
                ..Module::wasm(wasm)
            })
            .map_err(|e| e.to_string())
    };
    let mut out = Writer::default();
    out.u8(module.is_ok().into());
    match module {
        Ok(module) => {
            out.u8(module.native.is_some().into());
            put_said(&mut out, module.metadata());
            out.u64(kept().add(module));
        }
        Err(why) => out.str(&why),
    }
    out.bytes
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

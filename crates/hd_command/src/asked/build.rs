//! Kept source sets and built modules for `asked.rs` (`hd build`, `hd run`,
//! `hd install`). A source set and a module stay here, by handle number, until
//! the command ends: a module goes directly from `BlobArena` to a file or to an
//! engine, and the program `hd` needs only what it says of itself.
//!
//! cost: a module's bytes go straight to its file or engine, never through
//! `hd.wasm`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::CachePlace;
use hd_project::SourceSet as _;
#[cfg(feature = "native")]
use hd_run::artifact::Image;
use hd_run::artifact::{Native, Source};

use super::{flag, maybe_place, number, put_text, strings, text, whole};
use crate::disk::DiskSources;
use crate::engine::{self, EngineKind};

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

/// What this command has registered and compiled.
pub(crate) struct Kept {
    sets: Vec<Option<Arc<DiskSources>>>,
    modules: Vec<Option<Module>>,
}

pub(crate) fn kept() -> MutexGuard<'static, Kept> {
    static KEPT: Mutex<Kept> = Mutex::new(Kept {
        sets: Vec::new(),
        modules: Vec::new(),
    });
    crate::lock(&KEPT)
}

impl Kept {
    pub(crate) fn set(&self, at: usize) -> Result<Arc<DiskSources>, String> {
        self.sets
            .get(at)
            .cloned()
            .flatten()
            .ok_or_else(|| format!("there is no source set {at}"))
    }

    pub(super) fn keep_set(&mut self, sources: DiskSources) -> u64 {
        self.sets.push(Some(Arc::new(sources)));
        self.sets.len() as u64 - 1
    }

    pub(super) fn add(&mut self, module: Module) -> u64 {
        self.modules.push(Some(module));
        self.modules.len() as u64 - 1
    }

    /// Keeps `module` under the number `at`, which the program `hd` gave it.
    fn put(&mut self, at: usize, module: Module) -> Result<(), String> {
        // The program counts its modules from 0, and has none to spare.
        if at > self.modules.len() + 65_536 {
            return Err(format!("there is no module {at}"));
        }
        if at >= self.modules.len() {
            self.modules.resize_with(at + 1, || None);
        }
        self.modules[at] = Some(module);
        Ok(())
    }

    /// Takes the module `at`, whose number then names nothing.
    pub(crate) fn take(&mut self, at: usize) -> Result<Module, String> {
        let module = self.modules.get_mut(at).and_then(Option::take);
        module.ok_or_else(|| format!("there is no module {at}"))
    }
}

/// Whether `hd build` writes `NAME.wat` beside each module (`HD_WAT`): its
/// text, every function by hd's own name, runtime helpers included
/// (`call $rt:retain`), one instruction per line, so `scripts/ir-audit.py DIR`
/// reads the bench programs as it reads the stage baselines (#1973).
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

/// Registers disk source sets for the program `hd`, returning each set's
/// handle and optional identity hash.
pub(super) fn sets(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    super::set_jobs(r);
    let count = r.count();
    let mut out = Writer::default();
    out.u32(u32::try_from(count).unwrap_or(u32::MAX));
    for _ in 0..count {
        let (dir, src) = (r.str(), r.str());
        let paths = strings(r);
        let hashes: Option<Vec<Hash128>> =
            flag(r).then(|| (0..r.count()).map(|_| r.hash()).collect());
        let sources = DiskSources::of(dir, src, &paths, hashes.as_deref());
        let id = sources.identity();
        let stamps: Vec<Hash128> = if hashes.is_none() {
            sources.list().into_iter().map(|e| e.stamp).collect()
        } else {
            Vec::new()
        };
        let handle = kept().keep_set(sources);
        out.u64(handle);
        out.u8(u8::from(id.is_some()));
        if let Some(id) = id {
            out.hash(id);
        }
        if hashes.is_none() {
            out.len_of(&stamps);
            for s in stamps {
                out.hash(s);
            }
        }
    }
    whole(r)?;
    Ok(out.bytes)
}

/// Registers a single file (or stdin) as a source set, returning its handle
/// and optional identity hash.
pub(super) fn single(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let _span = hd_base::trace::span("phase", || "load package".to_owned());
    super::set_jobs(r);
    let (path, bytes) = (text(r), r.blob());
    whole(r)?;
    let sources = DiskSources::single(path.map(Path::new), bytes)?;
    let id = sources.identity();
    let handle = kept().keep_set(sources);
    let mut out = Writer::default();
    out.u64(handle);
    out.u8(u8::from(id.is_some()));
    if let Some(id) = id {
        out.hash(id);
    }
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

/// Parsed `SINK_ARTIFACT` metadata for a `"driver"` call.
pub(crate) struct ArtifactSink {
    /// [`Module::program`] of what is built.
    program: Option<Hash128>,
    place: Option<CachePlace>,
    key: Option<Hash128>,
    /// Whether the image is in a standalone executable.
    standalone: bool,
    image: Option<PathBuf>,
    default_native: bool,
    check_sets: Vec<usize>,
}

impl ArtifactSink {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        let program = flag(&mut r).then(|| r.hash());
        let place = maybe_place(&mut r);
        // A native image: whether with epoch checks, and the configuration of
        // a standalone executable.
        let native = flag(&mut r).then(|| (flag(&mut r), flag(&mut r).then(|| r.hash())));
        let image = text(&mut r).map(PathBuf::from);
        let default_native = flag(&mut r);
        let check_sets = (0..r.count()).map(|_| number(&mut r)).collect();
        whole(&r)?;
        // The key depends only on the module and the engine's settings, so
        // `hd run --release` reuses the code inside `build/release/NAME[.exe]`
        // (`cli.run.native-release`). What a standalone executable has besides
        // it, `there` checks.
        let key = match native.zip(place) {
            Some(((epochs, _), place)) => {
                let mut h = hd_base::StableHasher::new("native-image");
                h.hash(place.key());
                h.hash(engine::in_process::native_key(epochs)?);
                Some(h.finish())
            }
            None => None,
        };
        Ok(Self {
            program,
            place,
            key,
            standalone: native.is_some_and(|(_, config)| config.is_some()),
            image,
            default_native,
            check_sets,
        })
    }

    /// The image on disk if it is of the same inputs, with the key of the
    /// configuration of a standalone executable.
    fn there(&self) -> Result<Option<(Native, Option<Hash128>)>, String> {
        let Some((path, key)) = self.image.as_ref().zip(self.key) else {
            return Ok(None);
        };
        if self.standalone {
            let stub = engine::in_process::standalone_key()?;
            let found = engine::in_process::open_standalone_keys(path).ok();
            return Ok(found
                .filter(|(image, _, of)| image.key == key && *of == stub)
                .map(|(image, config, _)| (image, Some(config))));
        }
        let fits = |image: &Native| image.key == key;
        let found = Native::open(path).ok().filter(fits).or_else(|| {
            let inside = engine::in_process::open_standalone(path).ok();
            inside.filter(fits)
        });
        Ok(found.map(|image| (image, None)))
    }

    fn module(&self, wasm: Vec<u8>, key: Option<Hash128>) -> Module {
        Module {
            key: key.unwrap_or(Hash128(0)),
            linked: true,
            program: self.program,
            ..Module::wasm(wasm)
        }
    }

    /// Fast path before starting `DriverHost`: checks an up-to-date native
    /// image on disk, then a cached `.wasm` artifact at `place` (1 lookup).
    pub(crate) fn try_cached(&self, store: &dyn CacheStore) -> Result<Option<Vec<u8>>, String> {
        if let Some((there, config)) = self.there()? {
            return Ok(Some(encode_cached_module(Module::native(there), config)));
        }
        if let Some(wasm) = self.place.and_then(|p| p.read(store)) {
            return Ok(Some(encode_cached_module(
                self.module(wasm, self.key),
                None,
            )));
        }
        if writes_text() && self.default_native {
            return Err(
                "HD_WAT: a native image has no Wasm; build with `--format wasm`".to_owned(),
            );
        }
        Ok(None)
    }

    /// The answer to a `CMD_BUILD_MODULE` job: puts the lines of its panics in
    /// the module, keeps a build without a report, and deposits the [`Module`]
    /// into [`Kept`]. An answer without a module stays as it is.
    pub(crate) fn finish(
        &self,
        out: hd_driver::host::RawDriverOut,
        store: &dyn CacheStore,
    ) -> Result<Vec<u8>, String> {
        let mut r = Reader::new(&out.reply);
        if !flag(&mut r) {
            return Ok(out.reply);
        }
        let (wasm_id, pos_id) = (r.u32(), r.u32());
        let wat_names: Vec<(u32, &str)> = (0..r.count()).map(|_| (r.u32(), r.str())).collect();
        let c_tables = flag(&mut r).then(|| r.blob().to_vec());
        let reports = r.rest();
        let clean = Reader::new(reports).count() == 0;

        let mut wasm = out.blobs.read(wasm_id)?;
        let text = if wat_names.is_empty() {
            None
        } else {
            Some(wat_text(wasm.clone(), &wat_names).map_err(|e| format!("HD_WAT: {e}"))?)
        };
        let section = out.blobs.read(pos_id)?;
        hd_run::cut_section(&mut wasm, "hd.inlined");
        if hd_run::NativeProfiler::from_env().is_some() {
            wasm.extend(&section);
            crate::selfhost::name_functions(&mut wasm, &crate::selfhost::FUNCTION_NAMES, &[])?;
            hd_run::cut_section(&mut wasm, "hd.names");
        } else {
            hd_run::cut_section(&mut wasm, "hd.names");
            wasm.extend(&section);
        }
        let changed = self
            .check_sets
            .iter()
            .any(|&id| kept().set(id).is_ok_and(|s| s.changed()));
        if clean
            && !changed
            && let Some(place) = self.place
        {
            place.write(store, &wasm);
        }
        let module = self.module(wasm, self.key.filter(|_| clean));
        let mut ans = Writer { bytes: vec![1] };
        ans.bytes.extend_from_slice(reports);
        describe(&mut ans, module, text.as_deref(), c_tables, None);
        Ok(ans.bytes)
    }
}

fn encode_cached_module(module: Module, config_key: Option<Hash128>) -> Vec<u8> {
    let mut out = Writer::default();
    out.u8(1);
    // No reports.
    out.u32(0);
    describe(&mut out, module, None, None, config_key);
    out.bytes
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
    out.u8(c_tables.is_some().into());
    if let Some(c_tables) = c_tables {
        out.blob(&c_tables);
    }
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

/// A module that the program `hd` has for an engine: the image that it made of it
/// (`selfhost/src/unified/images.hd`), or its Wasm.
///
/// cost: its bytes once.
pub(super) fn module(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let at = number(r);
    if flag(r) {
        let native = image(r)?;
        whole(r)?;
        kept().put(at, Module::native(native))?;
        return Ok(Vec::new());
    }
    let linked = flag(r);
    let key = r.hash();
    let program = flag(r).then(|| r.hash());
    let wasm = r.blob().to_vec();
    whole(r)?;
    let module = Module {
        wasm,
        linked,
        native: None,
        key,
        program,
    };
    kept().put(at, module)?;
    Ok(Vec::new())
}

/// The image that the program `hd` made of a module, as the bytes of a `.native` file.
/// Before it is what a trace says of that, as of the engine's own compiles: whether a
/// build writes the image, the threads that it had, and how many functions it compiled,
/// reused and translated.
pub(crate) fn image(r: &mut Reader<'_>) -> Result<Native, String> {
    let (writes, jobs) = (flag(r), r.u32());
    let [compiled, reused, translated] = [r.u32(), r.u32(), r.u32()];
    let tell = |what: String| drop(hd_base::trace::span("phase", || what));
    if writes {
        tell(format!("native precompile jobs={jobs}"));
        tell(format!(
            "native precompile: compiled {compiled}, reused {reused}"
        ));
    } else if compiled == 0 && translated == 0 {
        tell("native load image".to_owned());
    } else {
        tell(format!("native compile jobs={jobs}"));
    }
    if !writes {
        tell(format!(
            "native: compiled {compiled}, reused {reused}, translated {translated}"
        ));
    }
    Native::from_bytes(r.blob().to_vec())
}

/// Opens the native image at a path, or the one in an executable there, under a
/// number: what it was made from, what it says of itself, and for an executable
/// the keys of its configuration and of its stub. Or why there is none.
pub(super) fn open_image(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (at, path, executable) = (number(r), PathBuf::from(r.str()), r.u8());
    whole(r)?;
    let found = match executable {
        0 => Native::open(&path).map(|image| (image, None)),
        1 => Native::open(&path)
            .or_else(|_| engine::in_process::open_standalone(&path))
            .map(|image| (image, None)),
        _ => engine::in_process::open_standalone_keys(&path)
            .map(|(image, config, stub)| (image, Some((config, stub)))),
    };
    let mut out = Writer::default();
    out.u8(found.is_ok().into());
    match found {
        Ok((image, baked)) => {
            out.hash(image.key);
            out.blob(&image.metadata);
            out.u8(baked.is_some().into());
            if let Some((config, stub)) = baked {
                out.hash(config);
                out.hash(stub);
            }
            kept().put(at, Module::native(image))?;
        }
        Err(why) => out.str(&why),
    }
    Ok(out.bytes)
}

/// The keys of the code that this engine makes, and of an executable's stub.
pub(super) fn image_keys(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (epochs, executable) = (flag(r), flag(r));
    whole(r)?;
    let mut out = Writer::default();
    out.hash(engine::in_process::native_key(epochs)?);
    if executable {
        out.hash(engine::in_process::standalone_key()?);
    }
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

/// The bytes of a module, which a durable run keeps.
///
/// cost: one copy of it.
pub(super) fn bytes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let module = number(r);
    whole(r)?;
    let kept = kept();
    let module = kept.modules.get(module).and_then(Option::as_ref);
    let module = module.ok_or("there is no such module")?;
    module.full_metadata().map(std::borrow::Cow::into_owned)
}

/// The `.native` file of `module`: the image that the program `hd` made, or else one
/// that the engine makes.
fn image_bytes(module: Module, artifact: &Path, epochs: bool) -> Result<Vec<u8>, String> {
    if let Some(native) = module.native {
        return match native.into_source() {
            Source::Memory(bytes) => Ok(bytes),
            Source::File(_) => Err("internal: the module is an image of a file".to_owned()),
        };
    }
    engine::in_process::precompile_reusing(&module.wasm, artifact, epochs, module.linked)
        .and_then(|bytes| hd_run::artifact::encode(bytes, &module.wasm, module.key))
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
    let bytes = image_bytes(module, artifact, epochs)?;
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
    let native_bytes = image_bytes(module, artifact, epochs)?;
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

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
use hd_run::artifact::Native;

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
}

impl Module {
    pub(crate) fn wasm(wasm: Vec<u8>) -> Module {
        Module {
            wasm,
            linked: false,
            native: None,
            key: Hash128(0),
        }
    }

    pub(crate) fn native(native: Native) -> Module {
        Module {
            wasm: Vec::new(),
            linked: false,
            key: native.key,
            native: Some(native),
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
    place: Option<CachePlace>,
    key: Option<Hash128>,
    image: Option<PathBuf>,
    default_native: bool,
    check_sets: Vec<usize>,
}

impl ArtifactSink {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        let place = maybe_place(&mut r);
        let native = flag(&mut r).then(|| flag(&mut r));
        let image = text(&mut r).map(PathBuf::from);
        let default_native = flag(&mut r);
        let check_sets = (0..r.count()).map(|_| number(&mut r)).collect();
        whole(&r)?;
        let key = match native.zip(place) {
            Some((epochs, place)) => {
                let mut h = hd_base::StableHasher::new("native-image");
                h.hash(place.key());
                h.hash(engine::in_process::native_key(epochs)?);
                Some(h.finish())
            }
            None => None,
        };
        Ok(Self {
            place,
            key,
            image,
            default_native,
            check_sets,
        })
    }

    /// Fast path before starting `DriverHost`: checks an up-to-date `.native`
    /// image on disk, then a cached `.wasm` artifact at `place` (1 lookup).
    pub(crate) fn try_cached(&self, store: &dyn CacheStore) -> Result<Option<Vec<u8>>, String> {
        if let Some(there) = self
            .image
            .as_ref()
            .zip(self.key)
            .and_then(|(path, key)| Native::open(path).ok().filter(|img| img.key == key))
        {
            return Ok(Some(encode_cached_module(Module::native(there))));
        }
        if let Some(wasm) = self.place.and_then(|p| p.read(store)) {
            let module = Module {
                key: self.key.unwrap_or(Hash128(0)),
                linked: true,
                ..Module::wasm(wasm)
            };
            return Ok(Some(encode_cached_module(module)));
        }
        if writes_text() && self.default_native {
            return Err(
                "HD_WAT: a native image has no Wasm; build with `--format wasm`".to_owned(),
            );
        }
        Ok(None)
    }

    /// Consumes a `CMD_BUILD_MODULE` reply from `DriverHost`, embeds the
    /// computed `hd.positions` section from `BlobArena`, caches clean builds,
    /// and deposits the resulting [`Module`] into [`Kept`].
    pub(crate) fn finish(
        &self,
        out: &hd_driver::host::RawDriverOut,
        store: &dyn CacheStore,
    ) -> Result<Vec<u8>, String> {
        let mut r = Reader::new(&out.reply);
        let reports_bytes = r.blob();
        let clean = flag(&mut r);
        let has_module = flag(&mut r);
        let mut ans = Writer::default();
        ans.bytes.extend_from_slice(reports_bytes);
        if !has_module {
            whole(&r)?;
            ans.u8(0);
            return Ok(ans.bytes);
        }
        let (wasm_id, pos_id) = (r.u32(), r.u32());
        let wat_names: Vec<(u32, &str)> = (0..r.count()).map(|_| (r.u32(), r.str())).collect();
        let c_tables = flag(&mut r).then(|| r.blob().to_vec());
        whole(&r)?;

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
        let module = Module {
            key: self.key.filter(|_| clean).unwrap_or(Hash128(0)),
            linked: true,
            ..Module::wasm(wasm)
        };
        ans.u8(1);
        describe(&mut ans, module, text.as_deref(), c_tables);
        Ok(ans.bytes)
    }
}

fn encode_cached_module(module: Module) -> Vec<u8> {
    let mut out = Writer::default();
    // Empty `write_reports` (0 reports).
    out.u32(0);
    out.u8(1);
    describe(&mut out, module, None, None);
    out.bytes
}

/// Keeps `module` and says its number, whether it is an image, and what it
/// says of itself.
fn describe(out: &mut Writer, module: Module, text: Option<&str>, c_tables: Option<Vec<u8>>) {
    out.u8(module.native.is_some().into());
    put_said(out, module.metadata());
    put_text(out, text);
    out.u8(c_tables.is_some().into());
    if let Some(c_tables) = c_tables {
        out.blob(&c_tables);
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
        std::fs::read(path)
            .map(Module::wasm)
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

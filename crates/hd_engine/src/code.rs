//! A module that can run, its image on disk, and which code is of which
//! module.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock, Weak};

use sha2::{Digest as _, Sha256};

use crate::compile::meta::{Extern, Meta};
use crate::compile::qbe::{FRAMED, INLINED, Loc, NO_LOC, Site};
use crate::compile::units::Units;
use crate::compile::{self, Code, Cold, Frame};
use crate::layout::{Layout, is_beside};
use crate::os::{Map, page_size};
use crate::types::{ExportType, ExternType, ImportType};
use crate::{CodeStore, Engine, Error, Result};

/// A compiled module.
#[derive(Clone)]
pub struct Module(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub engine: Engine,
    pub meta: Meta,
    pub layout: Layout,
    /// The module's bytes without its code.
    rest: Bytes,
    map: Map,
    /// Where in the mapping the code is, without its constants.
    code: Range<usize>,
    /// Where the constants after it end.
    end: usize,
    tables: Tables,
    /// How often each part of the code ran, if it records that.
    records: Option<Map>,
}

/// Function, entry, and cold trap/unwind tables of a module: owned vectors for
/// freshly compiled code, or zero-copy byte ranges inside `Inner::map` for a
/// deserialized `.cwasm` image. Keeping cold tables (`colds`, `locs`, `sites`,
/// `frames`) mapped avoids faulting their pages or allocating heap copies on
/// runs that never trap or sample (prior art: Wasmtime `MmapVec`, Go `pclntab`,
/// Mach-O `__unwind_info`).
enum Tables {
    Owned {
        funcs: Vec<u32>,
        entries: Vec<u32>,
        colds: Vec<Cold>,
        locs: Vec<Loc>,
        sites: Vec<Site>,
        frames: Vec<Frame>,
    },
    Mapped(MappedTables),
}

#[derive(Clone, Copy)]
struct TableSpan {
    /// Byte offset from `Inner::map.first()`.
    offset: usize,
    /// Number of records in the table.
    len: usize,
}

#[derive(Clone, Copy)]
struct MappedTables {
    funcs: TableSpan,
    entries: TableSpan,
    colds: TableSpan,
    locs: TableSpan,
    sites: TableSpan,
    frames: TableSpan,
    /// Byte range covering `funcs..frames` in the header's serialized order.
    raw_end: usize,
}

/// What an address in the code is of.
pub(crate) struct Place {
    pub func: u32,
    /// The location of the instruction that the code is of ([`Inner::inlined`]).
    pub offset: Option<u32>,
}

/// Where the return address of some code is.
#[allow(dead_code)] // Fields are inspected by x86-64; AArch64 uses x29/x30.
pub(crate) enum Return<'a> {
    /// As many bytes above the stack pointer.
    Framed(u32),
    /// At the stack pointer, but for what the first of these instructions, all
    /// that ran since there was no frame, have made of one.
    Unframed(&'a [u8]),
}

/// Some bytes, of the module itself or of the mapping of its image.
enum Bytes {
    Own(Box<[u8]>),
    Mapped(Range<usize>),
}

/// Where the code of every live module ends, with where it starts.
type Registry = RwLock<BTreeMap<usize, (usize, Weak<Inner>)>>;

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::default)
}

/// The module that has code at `pc`.
pub(crate) fn module_at(pc: usize) -> Option<Module> {
    let registry = registry().read().unwrap_or_else(PoisonError::into_inner);
    let (_, (start, module)) = registry.range(pc + 1..).next()?;
    if pc < *start {
        return None;
    }
    module.upgrade().map(Module)
}

/// The bytes of a module but those of its code section, whose place the
/// offsets of its frames keep, and of the sections that only tools read. Its
/// functions' names stay, which a profiler of the system may ask for: a module
/// has them if it was built for one.
fn without_code(wasm: &[u8]) -> Result<Vec<u8>> {
    let mut out = wasm.get(..8).unwrap_or_default().to_vec();
    let mut at = 8;
    while at < wasm.len() {
        let mut reader = wasmparser::BinaryReader::new(&wasm[at..], 0);
        let bad = compile::meta::bad;
        let id = reader.read_u8().map_err(bad)?;
        let size = reader.read_var_u32().map_err(bad)? as usize;
        let end = at + reader.current_position() + size;
        let name = |wasm| wasmparser::BinaryReader::new(wasm, 0).read_string().ok();
        // 10 is the code, and 0 a section with a name of its own.
        if id == 10 {
            // As many bodies, of no bytes.
            let count = wasmparser::BinaryReader::new(&wasm[end - size..end], 0)
                .read_var_u32()
                .map_err(bad)?;
            let mut empty = Vec::new();
            let mut left = count;
            while left > 0x7F {
                empty.push((left & 0x7F) as u8 | 0x80);
                left >>= 7;
            }
            empty.push(left as u8);
            empty.resize(empty.len() + count as usize, 0);
            out.push(10);
            let mut left = empty.len();
            while left > 0x7F {
                out.push((left & 0x7F) as u8 | 0x80);
                left >>= 7;
            }
            out.push(left as u8);
            out.extend(empty);
        } else if id != 0 || wasm.get(end - size..end).and_then(name) == Some("name") {
            out.extend(
                wasm.get(at..end)
                    .ok_or_else(|| Error::msg("a section is cut"))?,
            );
        }
        at = end;
    }
    Ok(out)
}

/// A file in `dir` for how often each of `sites` parts of a module's code ran,
/// a number of eight bytes each. The code itself counts there, so the numbers
/// are whole however the process ends. Threads do not wait for each other, so
/// a few runs of code that several run at once may be missing.
fn record_in(dir: &Path, sites: usize) -> Result<Map> {
    static MODULES: AtomicU64 = AtomicU64::new(0);
    let number = MODULES.fetch_add(1, Ordering::Relaxed);
    let name = format!("{sites}-{}-{number}.counts", std::process::id());
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join(name))?;
    let length = sites * size_of::<u64>();
    file.set_len(length as u64)?;
    if length == 0 {
        // No code counts there, and no system maps an empty file.
        return Map::reserve(1);
    }
    Map::shared(&file, length)
}

/// The first bytes of an image, and its version.
const MAGIC: u64 = u64::from_le_bytes(*b"hdengin5");

/// What an image starts with, each a little-endian word: the parts' lengths
/// say where they are, one after the other, and the code starts a page.
#[derive(Clone, Copy, Default)]
struct Header {
    magic: u64,
    compatibility: u64,
    /// The end of the module's part of the heap (`Layout::end`).
    end: u64,
    rest: u64,
    places: u64,
    funcs: u64,
    entries: u64,
    colds: u64,
    locs: u64,
    sites: u64,
    image: u64,
    text: u64,
    frames: u64,
}

const HEADER: usize = 13 * 8;

impl Header {
    fn words(&self) -> [u64; 13] {
        [
            self.magic,
            self.compatibility,
            self.end,
            self.rest,
            self.places,
            self.funcs,
            self.entries,
            self.colds,
            self.locs,
            self.sites,
            self.image,
            self.text,
            self.frames,
        ]
    }

    fn read(bytes: &[u8]) -> Option<Header> {
        let word = |k: usize| {
            Some(u64::from_le_bytes(
                bytes.get(k * 8..k * 8 + 8)?.try_into().ok()?,
            ))
        };
        Some(Header {
            magic: word(0)?,
            compatibility: word(1)?,
            end: word(2)?,
            rest: word(3)?,
            places: word(4)?,
            funcs: word(5)?,
            entries: word(6)?,
            colds: word(7)?,
            locs: word(8)?,
            sites: word(9)?,
            image: word(10)?,
            text: word(11)?,
            frames: word(12)?,
        })
    }

    /// Where the numbers, the module and the code start, and where all ends.
    fn places(&self) -> Option<[usize; 4]> {
        let numbers = self
            .places
            .checked_add(self.funcs)?
            .checked_add(self.entries)?
            .checked_add(self.colds.checked_mul(2)?)?
            .checked_add(self.locs.checked_mul(2)?)?
            .checked_add(self.sites.checked_mul(Site::WORDS as u64)?)?
            .checked_add(self.frames.checked_mul(2)?)?;
        let rest = usize::try_from(numbers.checked_mul(4)?)
            .ok()?
            .checked_add(HEADER)?;
        let image = rest
            .checked_add(usize::try_from(self.rest).ok()?)?
            .checked_next_multiple_of(page_size())?;
        Some([
            HEADER,
            rest,
            image,
            image.checked_add(usize::try_from(self.image).ok()?)?,
        ])
    }
}

impl Module {
    /// Compiles `wasm`.
    pub fn new(engine: &Engine, wasm: impl AsRef<[u8]>) -> Result<Module> {
        Module::compile(engine, wasm.as_ref(), None)
    }

    /// Compiles `wasm`, but for the functions that `store` has.
    pub fn with_store(engine: &Engine, wasm: &[u8], store: &mut dyn CodeStore) -> Result<Module> {
        Module::compile(engine, wasm, Some(store))
    }

    fn compile(engine: &Engine, wasm: &[u8], store: Option<&mut dyn CodeStore>) -> Result<Module> {
        let rest = without_code(wasm)?;
        let meta = Meta::read(&rest)?;
        // The numbers of a function's type are its hash.
        let mut numbers = hd_base::HashMap::default();
        for ty in &meta.types {
            if *numbers.entry(ty.number()).or_insert(ty) != ty {
                return Err(Error::msg(
                    "two function types of the module have one number",
                ));
            }
        }
        let store = store.map(|store| Units {
            store,
            engine: engine.compatibility(),
            module: Sha256::digest(wasm).into(),
        });
        let (layout, code) = compile::compile(wasm, &meta, engine.0.config.options, store)?;
        Module::of_code(engine, rest, meta, layout, code)
    }

    /// The module of the words that the translation made of it, and of its
    /// places.
    pub(crate) fn of_words(
        engine: &Engine,
        wasm: &[u8],
        places: Box<[i32]>,
        parts: &[&[u8]],
    ) -> Result<Module> {
        let rest = without_code(wasm)?;
        let meta = Meta::read(&rest)?;
        let layout =
            Layout::new(&meta, places, 0).ok_or_else(|| Error::msg("the places are cut"))?;
        let code = compile::of_words(&meta, parts)?;
        Module::of_code(engine, rest, meta, layout, code)
    }

    fn of_code(
        engine: &Engine,
        rest: Vec<u8>,
        meta: Meta,
        layout: Layout,
        code: Code,
    ) -> Result<Module> {
        let Code {
            image,
            text,
            funcs,
            entries,
            colds,
            locs,
            sites,
            frames,
        } = code;
        let map = Map::from_bytes(&image)?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            rest: Bytes::Own(rest.into()),
            map,
            code: 0..text as usize,
            end: image.len(),
            tables: Tables::Owned {
                funcs,
                entries,
                colds,
                locs,
                sites,
                frames,
            },
            records: None,
        };
        Module::register(inner)
    }

    /// Makes the code run and known.
    fn register(mut inner: Inner) -> Result<Module> {
        if let Some(dir) = &inner.engine.0.config.records {
            inner.records = Some(record_in(dir, inner.layout.counts())?);
        }
        inner
            .map
            .make_executable(inner.code.start, inner.end - inner.code.start)?;
        if let Some(profiler) = inner.engine.0.config.profiler {
            crate::symbols::register(profiler, &inner)?;
        }
        let base = inner.map.first() as usize;
        let code = base + inner.code.start..base + inner.code.end;
        let module = Arc::new(inner);
        let mut registry = registry().write().unwrap_or_else(PoisonError::into_inner);
        registry.insert(code.end, (code.start, Arc::downgrade(&module)));
        Ok(Module(module))
    }

    /// The module as bytes that [`Module::deserialize`] takes.
    pub fn serialize(&self) -> Result<Vec<u8>> {
        let inner = &*self.0;
        let count = |n: usize| n as u64;
        let header = Header {
            magic: MAGIC,
            compatibility: inner.engine.compatibility(),
            end: inner.layout.end.cast_unsigned(),
            rest: count(inner.rest().len()),
            places: count(inner.layout.places.len()),
            funcs: count(inner.funcs_len()),
            entries: count(inner.entries_len()),
            colds: count(inner.colds_len()),
            locs: count(inner.locs_len()),
            sites: count(inner.sites_len()),
            image: count(inner.end - inner.code.start),
            text: count(inner.code.len()),
            frames: count(inner.frames_len()),
        };
        let starts = header
            .places()
            .ok_or_else(|| Error::msg("the module is too large"))?;
        let mut out = Vec::with_capacity(starts[3]);
        out.extend(header.words().iter().flat_map(|word| word.to_le_bytes()));
        out.extend(
            inner
                .layout
                .places
                .iter()
                .flat_map(|place| place.cast_unsigned().to_le_bytes()),
        );
        match &inner.tables {
            Tables::Owned {
                funcs,
                entries,
                colds,
                locs,
                sites,
                frames,
            } => {
                let colds = colds.iter().flat_map(|cold| [cold.offset, cold.func]);
                let locs = locs.iter().flat_map(|loc| [loc.offset, loc.wasm]);
                let sites = sites.iter().flat_map(|site| site.words());
                let frames = frames.iter().flat_map(|f| [f.offset, f.size]);
                let numbers = funcs
                    .iter()
                    .chain(entries)
                    .copied()
                    .chain(colds)
                    .chain(locs)
                    .chain(sites)
                    .chain(frames);
                out.extend(numbers.flat_map(u32::to_le_bytes));
            }
            Tables::Mapped(mapped) => {
                out.extend_from_slice(inner.map_slice(mapped.funcs.offset..mapped.raw_end));
            }
        }
        out.extend(inner.rest());
        out.resize(starts[2], 0);
        // SAFETY: the code and its constants are mapped to read.
        out.extend(unsafe {
            std::slice::from_raw_parts(inner.address(0), inner.end - inner.code.start)
        });
        Ok(out)
    }

    /// The module of an image.
    ///
    /// # Safety
    /// `bytes` are what [`Module::serialize`] or
    /// [`Engine::precompile_module`] returned: the code in them runs.
    pub unsafe fn deserialize(engine: &Engine, bytes: impl AsRef<[u8]>) -> Result<Module> {
        let bytes = bytes.as_ref();
        let map = Map::from_bytes(bytes)?;
        Module::of_image(engine, map, bytes.len())
    }

    /// The module of an image file, whose code is read as it runs.
    ///
    /// # Safety
    /// As [`Module::deserialize`], and nothing changes the file while the
    /// module lives.
    #[expect(clippy::needless_pass_by_value, reason = "the module maps it")]
    pub unsafe fn deserialize_open_file(engine: &Engine, file: File) -> Result<Module> {
        let length = usize::try_from(file.metadata()?.len())?;
        if length < HEADER {
            return Err(Error::msg("the image is cut"));
        }
        Module::of_image(engine, Map::file(&file, length)?, length)
    }

    /// # Safety
    /// As [`Module::deserialize_open_file`].
    pub unsafe fn deserialize_file(engine: &Engine, path: impl AsRef<Path>) -> Result<Module> {
        // SAFETY: the caller's promise.
        unsafe { Module::deserialize_open_file(engine, File::open(path)?) }
    }

    fn of_image(engine: &Engine, map: Map, length: usize) -> Result<Module> {
        // SAFETY: the mapping holds as many bytes, which only it has.
        let bytes = unsafe { std::slice::from_raw_parts(map.first().cast_const(), length) };
        let refuse = |why: &str| Error::msg(format!("the image is {why}"));
        let header = Header::read(bytes).filter(|header| header.magic == MAGIC);
        let header = header.ok_or_else(|| refuse("not one of a module"))?;
        if header.compatibility != engine.compatibility() {
            return Err(refuse("of another version or other options"));
        }
        // Something else may follow the image.
        let starts = header
            .places()
            .filter(|starts| starts[3] <= length && header.text <= header.image);
        let [numbers, rest, code, end] = starts.ok_or_else(|| refuse("cut"))?;
        let part_end = header.end.cast_signed();
        if is_beside(part_end) {
            return Err(refuse(
                "of a module that shares another's memory, whose place is this process's",
            ));
        }
        let places_len = header.places as usize;
        let places_end = numbers + places_len * 4;
        let places: Box<[i32]> = bytes[numbers..places_end]
            .as_chunks()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word).cast_signed())
            .collect();
        let mut cursor = places_end;
        let mut take_span = |len: u64, stride_words: usize| {
            let len = len as usize;
            let span = TableSpan {
                offset: cursor,
                len,
            };
            cursor += len * stride_words * 4;
            span
        };
        let mapped = MappedTables {
            funcs: take_span(header.funcs, 1),
            entries: take_span(header.entries, 1),
            colds: take_span(header.colds, 2),
            locs: take_span(header.locs, 2),
            sites: take_span(header.sites, Site::WORDS),
            frames: take_span(header.frames, 2),
            raw_end: rest,
        };
        debug_assert_eq!(cursor, rest);
        let rest = rest..rest + header.rest as usize;
        let meta = Meta::read(&bytes[rest.clone()])?;
        let layout = Layout::new(&meta, places, part_end).ok_or_else(|| refuse("cut"))?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            rest: Bytes::Mapped(rest),
            map,
            code: code..code + header.text as usize,
            end,
            tables: Tables::Mapped(mapped),
            records: None,
        };
        Module::register(inner)
    }

    pub fn imports(&self) -> impl ExactSizeIterator<Item = ImportType<'_>> + '_ {
        let meta = &self.0.meta;
        meta.imports.iter().map(|import| ImportType {
            module: &import.module,
            name: &import.name,
            ty: meta.extern_type(import.ty),
        })
    }

    pub fn exports(&self) -> impl ExactSizeIterator<Item = ExportType<'_>> + '_ {
        let meta = &self.0.meta;
        meta.exports.iter().map(|(name, place)| ExportType {
            name,
            ty: meta.extern_type(*place),
        })
    }

    #[must_use]
    pub fn get_export(&self, name: &str) -> Option<ExternType> {
        self.export(name)
            .map(|place| self.0.meta.extern_type(place))
    }

    pub(crate) fn export(&self, name: &str) -> Option<Extern> {
        self.0
            .meta
            .exports
            .iter()
            .find(|(own, _)| own == name)
            .map(|(_, place)| *place)
    }

    #[must_use]
    pub fn engine(&self) -> &Engine {
        &self.0.engine
    }

    /// The memory of the module's image, with its code: whole pages.
    #[must_use]
    pub fn image_range(&self) -> Range<*const u8> {
        let first = self.0.map.first().cast_const();
        first..first.wrapping_add(self.0.map.length())
    }
}

impl std::fmt::Debug for Module {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Module({:?})", self.image_range())
    }
}

impl Inner {
    /// Where code counts how often it runs, or 0 if it does not.
    pub fn records(&self) -> u64 {
        self.records.as_ref().map_or(0, |map| map.first() as u64)
    }

    pub fn rest(&self) -> &[u8] {
        match &self.rest {
            Bytes::Own(bytes) => bytes,
            // SAFETY: the mapping holds the range, to read, as long as `self`.
            Bytes::Mapped(range) => unsafe {
                std::slice::from_raw_parts(self.map.first().add(range.start), range.len())
            },
        }
    }

    /// The bytes of a data segment.
    pub fn data(&self, segment: usize) -> &[u8] {
        &self.rest()[self.meta.data[segment].bytes.clone()]
    }

    /// All functions' code, which the numbers of their places count from.
    pub fn machine_code(&self) -> &[u8] {
        // SAFETY: the mapping holds the range, to read, as long as `self`.
        unsafe { std::slice::from_raw_parts(self.address(0), self.code.len()) }
    }

    fn address(&self, offset: usize) -> *const u8 {
        // SAFETY: an offset is of the code or its end.
        unsafe { self.map.first().add(self.code.start + offset) }
    }

    fn map_slice(&self, range: Range<usize>) -> &[u8] {
        // SAFETY: every validated image range stays inside `self.map` and lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.map.first().add(range.start), range.len()) }
    }

    fn mapped_word(&self, span: TableSpan, index: usize, word: usize, stride_words: usize) -> u32 {
        debug_assert!(index < span.len && word < stride_words);
        let at = span.offset + (index * stride_words + word) * 4;
        // SAFETY: `Header::places` validated the span inside `self.map`.
        let bytes = unsafe { std::slice::from_raw_parts(self.map.first().add(at), 4) };
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    fn mapped_partition_point(
        &self,
        span: TableSpan,
        start: usize,
        stride_words: usize,
        pred: impl Fn(u32) -> bool,
    ) -> usize {
        let mut lo = start;
        let mut hi = span.len;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if pred(self.mapped_word(span, mid, 0, stride_words)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo - start
    }

    pub fn funcs_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { funcs, .. } => funcs.len(),
            Tables::Mapped(m) => m.funcs.len,
        }
    }

    pub fn entries_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { entries, .. } => entries.len(),
            Tables::Mapped(m) => m.entries.len,
        }
    }

    pub fn colds_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { colds, .. } => colds.len(),
            Tables::Mapped(m) => m.colds.len,
        }
    }

    fn locs_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { locs, .. } => locs.len(),
            Tables::Mapped(m) => m.locs.len,
        }
    }

    fn sites_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { sites, .. } => sites.len(),
            Tables::Mapped(m) => m.sites.len,
        }
    }

    fn frames_len(&self) -> usize {
        match &self.tables {
            Tables::Owned { frames, .. } => frames.len(),
            Tables::Mapped(m) => m.frames.len,
        }
    }

    pub fn func_offset(&self, index: usize) -> u32 {
        match &self.tables {
            Tables::Owned { funcs, .. } => funcs[index],
            Tables::Mapped(m) => self.mapped_word(m.funcs, index, 0, 1),
        }
    }

    pub fn entry_offset(&self, index: usize) -> u32 {
        match &self.tables {
            Tables::Owned { entries, .. } => entries[index],
            Tables::Mapped(m) => self.mapped_word(m.entries, index, 0, 1),
        }
    }

    pub fn cold_at(&self, index: usize) -> Cold {
        match &self.tables {
            Tables::Owned { colds, .. } => colds[index],
            Tables::Mapped(m) => Cold {
                offset: self.mapped_word(m.colds, index, 0, 2),
                func: self.mapped_word(m.colds, index, 1, 2),
            },
        }
    }

    fn loc_at(&self, index: usize) -> Loc {
        match &self.tables {
            Tables::Owned { locs, .. } => locs[index],
            Tables::Mapped(m) => Loc {
                offset: self.mapped_word(m.locs, index, 0, 2),
                wasm: self.mapped_word(m.locs, index, 1, 2),
            },
        }
    }

    fn site_at(&self, index: usize) -> Site {
        match &self.tables {
            Tables::Owned { sites, .. } => sites[index],
            Tables::Mapped(m) => Site {
                place: self.mapped_word(m.sites, index, 0, Site::WORDS),
                body: self.mapped_word(m.sites, index, 1, Site::WORDS),
                func: self.mapped_word(m.sites, index, 2, Site::WORDS),
                caller: self.mapped_word(m.sites, index, 3, Site::WORDS),
            },
        }
    }

    fn frame_at(&self, index: usize) -> Frame {
        match &self.tables {
            Tables::Owned { frames, .. } => frames[index],
            Tables::Mapped(m) => Frame {
                offset: self.mapped_word(m.frames, index, 0, 2),
                size: self.mapped_word(m.frames, index, 1, 2),
            },
        }
    }

    fn loc_for(&self, offset: u32) -> Option<Loc> {
        let after = match &self.tables {
            Tables::Owned { locs, .. } => locs.partition_point(|loc| loc.offset <= offset),
            Tables::Mapped(m) => self.mapped_partition_point(m.locs, 0, 2, |at| at <= offset),
        };
        after.checked_sub(1).map(|i| self.loc_at(i))
    }

    /// The code of a function, or of an import's way to the host.
    pub fn function(&self, func: u32) -> *const u8 {
        self.address(self.func_offset(func as usize) as usize)
    }

    /// The code that calls a function of `func`'s type from the host.
    pub fn entry(&self, func: u32) -> *const u8 {
        self.address(self.entry_offset(self.meta.funcs[func as usize] as usize) as usize)
    }

    /// Which code is at `pc`. None for that of an import or an entry.
    pub fn place(&self, pc: usize) -> Option<Place> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let first_cold = (self.colds_len() > 0).then(|| self.cold_at(0));
        let (func, start) = match first_cold {
            Some(first) if first.offset <= offset => {
                let after = match &self.tables {
                    Tables::Owned { colds, .. } => {
                        colds.partition_point(|cold| cold.offset <= offset)
                    }
                    Tables::Mapped(m) => {
                        self.mapped_partition_point(m.colds, 0, 2, |at| at <= offset)
                    }
                };
                let cold = self.cold_at(after - 1);
                (cold.func as usize, cold.offset)
            }
            _ => {
                let own = self.meta.imported_funcs as usize;
                // The functions are in the order of their indices, the
                // imports' and the entries' code before them.
                let after = match &self.tables {
                    Tables::Owned { funcs, .. } => {
                        funcs[own..].partition_point(|start| *start <= offset)
                    }
                    Tables::Mapped(m) => {
                        self.mapped_partition_point(m.funcs, own, 1, |start| start <= offset)
                    }
                };
                let func = own + after.checked_sub(1)?;
                (func, self.func_offset(func))
            }
        };
        let loc = self.loc_for(offset).filter(|loc| loc.offset >= start);
        Some(Place {
            func: u32::try_from(func).ok()?,
            offset: loc
                .map(|loc| loc.wasm & !FRAMED)
                .filter(|wasm| *wasm != NO_LOC),
        })
    }

    /// Where the return address of the code at `pc` is, which may be of a
    /// function, an import or an entry.
    pub fn returns(&self, pc: usize) -> Option<Return<'_>> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let after = match &self.tables {
            Tables::Owned { frames, .. } => frames.partition_point(|frame| frame.offset <= offset),
            Tables::Mapped(m) => self.mapped_partition_point(m.frames, 0, 2, |at| at <= offset),
        };
        let frame = self.frame_at(after.checked_sub(1)?);
        let loc = self
            .loc_for(offset)
            .filter(|loc| loc.offset >= frame.offset);
        if loc.is_some_and(|loc| loc.wasm & FRAMED != 0) {
            return Some(Return::Framed(frame.size));
        }
        let from = loc.map_or(frame.offset, |loc| loc.offset);
        // SAFETY: the code is mapped to read as long as `self`, and `offset` is
        // in it: a frame is of code, and `pc` of the same.
        Some(Return::Unframed(unsafe {
            std::slice::from_raw_parts(self.address(from as usize), (offset - from) as usize)
        }))
    }

    /// For a location in a body that is instead of a call: the function, where
    /// the instruction is in the Wasm, and the call's location.
    pub fn inlined(&self, offset: u32) -> Option<(u32, u32, u32)> {
        if offset < INLINED {
            return None;
        }
        let after = match &self.tables {
            Tables::Owned { sites, .. } => sites.partition_point(|site| site.place <= offset),
            Tables::Mapped(m) => {
                self.mapped_partition_point(m.sites, 0, Site::WORDS, |place| place <= offset)
            }
        };
        let site = self.site_at(after.checked_sub(1)?);
        Some((site.func, site.body + (offset - site.place), site.caller))
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let end = self.map.first() as usize + self.code.end;
        registry()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&end);
    }
}

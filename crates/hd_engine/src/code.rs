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

use crate::compile::meta::{Constant, Data, Element, Extern, Import, Meta, Step};
use crate::compile::qbe::{FRAMED, INLINED, NO_LOC, Site};
use crate::compile::units::Units;
use crate::compile::{self, Code};
use crate::layout::{Layout, is_beside};
use crate::os::{Map, page_size};
use crate::types::{
    ExportType, ExternType, FuncType, GlobalType, ImportType, MemoryType, TableType, ValType,
};
use crate::{CodeStore, Engine, Error, Result};

/// A compiled module.
#[derive(Clone)]
pub struct Module(pub(crate) Arc<Inner>);

/// Byte ranges inside a mapped image for runtime metadata and its lazy
/// instantiation tables (`starts` and `elements`), avoiding both Wasm parsing
/// and per-global/per-element heap allocations on load.
#[derive(Clone)]
pub(crate) struct MappedMeta {
    /// Whole serialized binary metadata blob (copied verbatim by `Module::serialize`).
    whole: Range<usize>,
    /// Encoded global initializer stream, streamed directly in `Instance::fill`.
    starts: Range<usize>,
    /// Encoded element segment stream, streamed directly in `Instance::fill`.
    elements: Range<usize>,
}

pub(crate) struct Inner {
    pub engine: Engine,
    pub meta: Meta,
    pub layout: Layout,
    /// Pre-parsed binary metadata ranges inside `map` when loaded from an image.
    mapped_meta: Option<MappedMeta>,
    /// The module's bytes without its code.
    rest: Bytes,
    map: Map,
    /// Where in the mapping the code is, without its constants.
    code: Range<usize>,
    /// Where the constants after it end.
    end: usize,
    /// The tables that say what code is where, as an image has them.
    numbers: Bytes,
    /// Where each table starts in those, in words, and where the last ends.
    tables: [usize; 7],
    /// How often each part of the code ran, if it records that.
    records: Option<Map>,
}

/// The tables of a module: where each function's code is, that of each type's
/// entry, what has a cold part, the locations, what is in place of a call, and
/// the frames. They stay in the image's mapping, as Wasmtime's and Go's
/// `pclntab` do, so a run that never stops reads no page of them.
const FUNCS: usize = 0;
const ENTRIES: usize = 1;
const COLDS: usize = 2;
const LOCS: usize = 3;
const SITES: usize = 4;
const FRAMES: usize = 5;

/// A row of a table: numbers of four bytes, of which the first is a place in
/// the code, or a location.
type Row<const N: usize> = [[u8; 4]; N];

/// The numbers of a row.
fn read<const N: usize>(row: &Row<N>) -> [u32; N] {
    row.map(u32::from_le_bytes)
}

/// The last of `rows` that starts at or before `place`. Cost: the logarithm of
/// how many there are.
fn last_at<const N: usize>(rows: &[Row<N>], place: u32) -> Option<[u32; N]> {
    let after = rows.partition_point(|row| u32::from_le_bytes(row[0]) <= place);
    rows.get(after.checked_sub(1)?).map(read)
}

/// Where tables of so many rows start, in words, and where the last ends.
fn table_starts([funcs, entries, colds, locs, sites, frames]: [usize; 6]) -> [usize; 7] {
    let words = [
        funcs,
        entries,
        2 * colds,
        2 * locs,
        Site::WORDS * sites,
        2 * frames,
    ];
    let mut out = [0; 7];
    for (k, words) in words.into_iter().enumerate() {
        out[k + 1] = out[k] + words;
    }
    out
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
const MAGIC: u64 = u64::from_le_bytes(*b"hdengin6");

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
    /// Flat binary runtime metadata (`encode_meta`), eliminating Wasm parsing
    /// at load time.
    meta: u64,
}

const HEADER: usize = 14 * 8;

impl Header {
    fn words(&self) -> [u64; 14] {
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
            self.meta,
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
            meta: word(13)?,
        })
    }

    /// Where the numbers, binary metadata, raw module bytes, and code start,
    /// and where all ends.
    fn places(&self) -> Option<[usize; 5]> {
        let numbers = self
            .places
            .checked_add(self.funcs)?
            .checked_add(self.entries)?
            .checked_add(self.colds.checked_mul(2)?)?
            .checked_add(self.locs.checked_mul(2)?)?
            .checked_add(self.sites.checked_mul(Site::WORDS as u64)?)?
            .checked_add(self.frames.checked_mul(2)?)?;
        let meta = usize::try_from(numbers.checked_mul(4)?)
            .ok()?
            .checked_add(HEADER)?;
        let rest = meta.checked_add(usize::try_from(self.meta).ok()?)?;
        let image = rest
            .checked_add(usize::try_from(self.rest).ok()?)?
            .checked_next_multiple_of(page_size())?;
        Some([
            HEADER,
            meta,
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
        let tables = table_starts([
            funcs.len(),
            entries.len(),
            colds.len(),
            locs.len(),
            sites.len(),
            frames.len(),
        ]);
        let mut numbers = Vec::with_capacity(tables[6] * 4);
        numbers.extend(
            (funcs.iter().chain(&entries).copied())
                .chain(colds.iter().flat_map(|cold| [cold.offset, cold.func]))
                .chain(locs.iter().flat_map(|loc| [loc.offset, loc.wasm]))
                .chain(sites.iter().flat_map(|site| site.words()))
                .chain(frames.iter().flat_map(|f| [f.offset, f.size]))
                .flat_map(u32::to_le_bytes),
        );
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            mapped_meta: None,
            rest: Bytes::Own(rest.into()),
            map,
            code: 0..text as usize,
            end: image.len(),
            numbers: Bytes::Own(numbers.into()),
            tables,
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
        let owned_meta: Vec<u8>;
        let meta_bytes: &[u8] = if let Some(mapped) = &inner.mapped_meta {
            inner.map_range(mapped.whole.clone())
        } else {
            owned_meta = encode_meta(&inner.meta);
            &owned_meta
        };
        let count = |n: usize| n as u64;
        let header = Header {
            magic: MAGIC,
            compatibility: inner.engine.compatibility(),
            end: inner.layout.end.cast_unsigned(),
            rest: count(inner.rest().len()),
            places: count(inner.layout.places.len()),
            funcs: count(inner.funcs().len()),
            entries: count(inner.entries().len()),
            colds: count(inner.colds().len()),
            locs: count(inner.rows::<2>(LOCS).len()),
            sites: count(inner.rows::<{ Site::WORDS }>(SITES).len()),
            image: count(inner.end - inner.code.start),
            text: count(inner.code.len()),
            frames: count(inner.rows::<2>(FRAMES).len()),
            meta: count(meta_bytes.len()),
        };
        let starts = header
            .places()
            .ok_or_else(|| Error::msg("the module is too large"))?;
        let mut out = Vec::with_capacity(starts[4]);
        out.extend(header.words().iter().flat_map(|word| word.to_le_bytes()));
        let places = inner.layout.places.iter();
        out.extend(places.flat_map(|place| place.to_le_bytes()));
        out.extend(inner.bytes(&inner.numbers));
        out.extend(meta_bytes);
        out.extend(inner.rest());
        out.resize(starts[3], 0);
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
            .filter(|starts| starts[4] <= length && header.text <= header.image);
        let [numbers, meta_at, rest, code, end] = starts.ok_or_else(|| refuse("cut"))?;
        let part_end = header.end.cast_signed();
        if is_beside(part_end) {
            return Err(refuse(
                "of a module that shares another's memory, whose place is this process's",
            ));
        }
        let tables = table_starts(
            [
                header.funcs,
                header.entries,
                header.colds,
                header.locs,
                header.sites,
                header.frames,
            ]
            .map(|rows| rows as usize),
        );
        let numbers = numbers..numbers + header.places as usize * 4;
        let places = bytes[numbers.clone()].as_chunks().0;
        let places = places
            .iter()
            .map(|word| i32::from_le_bytes(*word))
            .collect();
        let numbers = numbers.end..meta_at;
        let (meta, mapped_meta) = decode_meta(&bytes[meta_at..rest], meta_at, header.rest as usize)
            .ok_or_else(|| refuse("cut"))?;
        let rest = rest..rest + header.rest as usize;
        let layout = Layout::new(&meta, places, part_end).ok_or_else(|| refuse("cut"))?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            mapped_meta: Some(mapped_meta),
            rest: Bytes::Mapped(rest),
            map,
            code: code..code + header.text as usize,
            end,
            numbers: Bytes::Mapped(numbers),
            tables,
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
        self.bytes(&self.rest)
    }

    fn map_range(&self, range: Range<usize>) -> &[u8] {
        // SAFETY: every validated image range stays inside `self.map` and lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.map.first().add(range.start), range.len()) }
    }

    /// Mapped global-initializer byte stream when loaded from an image,
    /// avoiding per-global `Box<[Step]>` heap allocations at load time.
    pub(crate) fn mapped_starts(&self) -> Option<&[u8]> {
        self.mapped_meta
            .as_ref()
            .map(|m| self.map_range(m.starts.clone()))
    }

    /// Mapped element-segment byte stream when loaded from an image,
    /// avoiding `Vec<Option<u32>>` heap allocations at load time.
    pub(crate) fn mapped_elements(&self) -> Option<&[u8]> {
        self.mapped_meta
            .as_ref()
            .map(|m| self.map_range(m.elements.clone()))
    }

    fn bytes<'a>(&'a self, of: &'a Bytes) -> &'a [u8] {
        match of {
            Bytes::Own(bytes) => bytes,
            Bytes::Mapped(range) => self.map_range(range.clone()),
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

    /// The rows of table `at`.
    fn rows<const N: usize>(&self, at: usize) -> &[Row<N>] {
        let words = self.bytes(&self.numbers).as_chunks().0;
        words[self.tables[at]..self.tables[at + 1]].as_chunks().0
    }

    /// Where the code of each function starts.
    pub fn funcs(&self) -> &[[u8; 4]] {
        self.rows::<1>(FUNCS).as_flattened()
    }

    /// Where the code that enters a function of each type starts.
    pub fn entries(&self) -> &[[u8; 4]] {
        self.rows::<1>(ENTRIES).as_flattened()
    }

    /// Where the cold part of a function starts, and which function's it is.
    pub fn colds(&self) -> &[Row<2>] {
        self.rows(COLDS)
    }

    /// The code of a function, or of an import's way to the host.
    pub fn function(&self, func: u32) -> *const u8 {
        self.address(u32::from_le_bytes(self.funcs()[func as usize]) as usize)
    }

    /// The code that calls a function of `func`'s type from the host.
    pub fn entry(&self, func: u32) -> *const u8 {
        self.address(
            u32::from_le_bytes(self.entries()[self.meta.funcs[func as usize] as usize]) as usize,
        )
    }

    /// Which code is at `pc`. None for that of an import or an entry.
    pub fn place(&self, pc: usize) -> Option<Place> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let (func, start) = if let Some([start, func]) = last_at(self.colds(), offset) {
            (func as usize, start)
        } else {
            let own = self.meta.imported_funcs as usize;
            // The functions are in the order of their indices, the
            // imports' and the entries' code before them.
            let funcs = &self.rows::<1>(FUNCS)[own..];
            let after = funcs.partition_point(|row| read(row)[0] <= offset);
            let func = after.checked_sub(1)?;
            (own + func, read(&funcs[func])[0])
        };
        let loc = last_at(self.rows(LOCS), offset).filter(|[at, _]| *at >= start);
        Some(Place {
            func: u32::try_from(func).ok()?,
            offset: loc
                .map(|[_, wasm]| wasm & !FRAMED)
                .filter(|wasm| *wasm != NO_LOC),
        })
    }

    /// Where the return address of the code at `pc` is, which may be of a
    /// function, an import or an entry.
    pub fn returns(&self, pc: usize) -> Option<Return<'_>> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let [start, size] = last_at(self.rows(FRAMES), offset)?;
        let loc = last_at(self.rows(LOCS), offset).filter(|[at, _]| *at >= start);
        if loc.is_some_and(|[_, wasm]| wasm & FRAMED != 0) {
            return Some(Return::Framed(size));
        }
        let from = loc.map_or(start, |[at, _]| at);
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
        let [place, body, func, caller] = last_at(self.rows(SITES), offset)?;
        Some((func, body + (offset - place), caller))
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

// ---------------------------------------------------------------------------
// Flat binary runtime metadata codec (`hdengin6`)
//
// Serializes the pre-parsed `Meta` tables needed at runtime into a compact
// little-endian byte stream so `Module::of_image` skips `wasmparser`,
// canonical type hashing, and per-global/per-element heap allocations.
// Cost: O(meta) at serialize; O(types + imports + funcs + globals) at load,
// with zero heap allocations for `starts` and `elements`.
// ---------------------------------------------------------------------------

const CONST_I32_ZERO: u8 = 0x80;
const CONST_I64_ZERO: u8 = 0x81;
const CONST_I32: u8 = 0x82;
const CONST_I64: u8 = 0x83;
const CONST_F32: u8 = 0x84;
const CONST_F64: u8 = 0x85;
const CONST_STEPS: u8 = 0x86;

fn encode_val_type(ty: ValType) -> u8 {
    match ty {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        ValType::F64 => 3,
        ValType::V128 => 4,
    }
}

fn decode_val_type(tag: u8) -> Option<ValType> {
    match tag {
        0 => Some(ValType::I32),
        1 => Some(ValType::I64),
        2 => Some(ValType::F32),
        3 => Some(ValType::F64),
        4 => Some(ValType::V128),
        _ => None,
    }
}

fn encode_extern(out: &mut Vec<u8>, place: Extern) {
    let (tag, idx) = match place {
        Extern::Func(i) => (0u8, i),
        Extern::Table(i) => (1u8, i),
        Extern::Memory(i) => (2u8, i),
        Extern::Global(i) => (3u8, i),
    };
    out.push(tag);
    out.extend_from_slice(&idx.to_le_bytes());
}

fn encode_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn encode_constant(out: &mut Vec<u8>, steps: &[Step]) {
    match steps {
        [Step::I32(0)] => out.push(CONST_I32_ZERO),
        [Step::I64(0)] => out.push(CONST_I64_ZERO),
        [Step::I32(v)] => {
            out.push(CONST_I32);
            out.extend_from_slice(&v.to_le_bytes());
        }
        [Step::I64(v)] => {
            out.push(CONST_I64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        [Step::F32(v)] => {
            out.push(CONST_F32);
            out.extend_from_slice(&v.to_le_bytes());
        }
        [Step::F64(v)] => {
            out.push(CONST_F64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        _ => {
            out.push(CONST_STEPS);
            out.extend_from_slice(&(steps.len() as u32).to_le_bytes());
            for step in steps {
                match *step {
                    Step::I32(v) => {
                        out.push(0);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Step::I64(v) => {
                        out.push(1);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Step::F32(v) => {
                        out.push(2);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Step::F64(v) => {
                        out.push(3);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Step::V128(v) => {
                        out.push(4);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Step::Global(g) => {
                        out.push(5);
                        out.extend_from_slice(&g.to_le_bytes());
                    }
                    Step::Func(f) => {
                        out.push(6);
                        out.extend_from_slice(&f.to_le_bytes());
                    }
                    Step::Null => out.push(7),
                    Step::I32Add => out.push(8),
                    Step::I32Sub => out.push(9),
                    Step::I32Mul => out.push(10),
                    Step::I64Add => out.push(11),
                    Step::I64Sub => out.push(12),
                    Step::I64Mul => out.push(13),
                }
            }
        }
    }
}

fn encode_meta(meta: &Meta) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        64 + meta.funcs.len() * 4 + meta.globals.len() * 4 + meta.imports.len() * 24,
    );
    let push_u32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let push_u64 = |out: &mut Vec<u8>, v: u64| out.extend_from_slice(&v.to_le_bytes());

    push_u32(&mut out, meta.types.len() as u32);
    push_u32(&mut out, meta.imports.len() as u32);
    push_u32(&mut out, meta.funcs.len() as u32);
    push_u32(&mut out, meta.tables.len() as u32);
    push_u32(&mut out, meta.memories.len() as u32);
    push_u32(&mut out, meta.globals.len() as u32);
    push_u32(&mut out, meta.imported_funcs);
    push_u32(&mut out, meta.imported_tables);
    push_u32(&mut out, meta.imported_memories);
    push_u32(&mut out, meta.imported_globals);
    push_u32(&mut out, meta.exports.len() as u32);
    push_u32(&mut out, meta.data.len() as u32);
    push_u32(&mut out, meta.start.unwrap_or(u32::MAX));

    for ty in &meta.types {
        push_u32(&mut out, ty.params().len() as u32);
        push_u32(&mut out, ty.results().len() as u32);
        out.extend(ty.params().map(encode_val_type));
        out.extend(ty.results().map(encode_val_type));
    }
    for import in &meta.imports {
        encode_str(&mut out, &import.module);
        encode_str(&mut out, &import.name);
        encode_extern(&mut out, import.ty);
    }
    for &f in &meta.funcs {
        push_u32(&mut out, f);
    }
    for ty in &meta.tables {
        push_u64(&mut out, ty.minimum());
        match ty.maximum() {
            Some(max) => {
                out.push(1);
                push_u64(&mut out, max);
            }
            None => out.push(0),
        }
    }
    for ty in &meta.memories {
        push_u64(&mut out, ty.minimum());
        let flags = u8::from(ty.maximum().is_some())
            | (u8::from(ty.is_64()) << 1)
            | (u8::from(ty.is_shared()) << 2);
        out.push(flags);
        if let Some(max) = ty.maximum() {
            push_u64(&mut out, max);
        }
    }
    for ty in &meta.globals {
        out.push(encode_val_type(*ty.content()));
        out.push(u8::from(ty.mutable()));
    }
    for (name, place) in &meta.exports {
        encode_str(&mut out, name);
        encode_extern(&mut out, *place);
    }
    for seg in &meta.data {
        match &seg.active {
            Some((mem, offset)) => {
                out.push(1);
                push_u32(&mut out, *mem);
                encode_constant(&mut out, offset);
            }
            None => out.push(0),
        }
        push_u64(&mut out, seg.bytes.start as u64);
        push_u64(&mut out, seg.bytes.end as u64);
    }

    // Length-prefixed `starts` stream (read directly in `Instance::fill`).
    let starts_len_at = out.len();
    push_u32(&mut out, 0);
    let starts_body = out.len();
    push_u32(&mut out, meta.starts.len() as u32);
    for constant in &meta.starts {
        encode_constant(&mut out, constant);
    }
    let starts_len = (out.len() - starts_body) as u32;
    out[starts_len_at..starts_len_at + 4].copy_from_slice(&starts_len.to_le_bytes());

    // Length-prefixed `elements` stream (read directly in `Instance::fill`).
    let elems_len_at = out.len();
    push_u32(&mut out, 0);
    let elems_body = out.len();
    push_u32(&mut out, meta.elements.len() as u32);
    for Element { active, items } in &meta.elements {
        match active {
            Some((table, offset)) => {
                out.push(1);
                push_u32(&mut out, *table);
                encode_constant(&mut out, offset);
            }
            None => out.push(0),
        }
        push_u32(&mut out, items.len() as u32);
        for item in items {
            let encoded = item.and_then(|f| f.checked_add(1)).unwrap_or(0);
            push_u32(&mut out, encoded);
        }
    }
    let elems_len = (out.len() - elems_body) as u32;
    out[elems_len_at..elems_len_at + 4].copy_from_slice(&elems_len.to_le_bytes());

    out
}

pub(crate) struct BinReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> BinReader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        let slice = self.take(4)?;
        Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        let slice = self.take(8)?;
        Some(u64::from_le_bytes(slice.try_into().ok()?))
    }

    pub(crate) fn u128(&mut self) -> Option<u128> {
        let slice = self.take(16)?;
        Some(u128::from_le_bytes(slice.try_into().ok()?))
    }

    pub(crate) fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn string(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    }

    fn ext(&mut self) -> Option<Extern> {
        let tag = self.u8()?;
        let idx = self.u32()?;
        match tag {
            0 => Some(Extern::Func(idx)),
            1 => Some(Extern::Table(idx)),
            2 => Some(Extern::Memory(idx)),
            3 => Some(Extern::Global(idx)),
            _ => None,
        }
    }

    /// Evaluates an encoded constant expression directly without allocating
    /// a `Box<[Step]>`. Only falls back to a small stack `Vec` for multi-step
    /// constant expressions.
    pub(crate) fn eval_constant(
        &mut self,
        mut eval: impl FnMut(&[Step]) -> Result<crate::Val>,
    ) -> Result<crate::Val> {
        let cut = || Error::msg("the image is cut");
        match self.u8().ok_or_else(cut)? {
            CONST_I32_ZERO => Ok(crate::Val::I32(0)),
            CONST_I64_ZERO => Ok(crate::Val::I64(0)),
            CONST_I32 => Ok(crate::Val::I32(self.u32().ok_or_else(cut)?.cast_signed())),
            CONST_I64 => Ok(crate::Val::I64(self.u64().ok_or_else(cut)?.cast_signed())),
            CONST_F32 => Ok(crate::Val::F32(self.u32().ok_or_else(cut)?)),
            CONST_F64 => Ok(crate::Val::F64(self.u64().ok_or_else(cut)?)),
            CONST_STEPS => {
                let len = self.u32().ok_or_else(cut)? as usize;
                let mut steps = Vec::with_capacity(len);
                for _ in 0..len {
                    steps.push(self.step().ok_or_else(cut)?);
                }
                eval(&steps)
            }
            _ => Err(cut()),
        }
    }

    fn constant(&mut self) -> Option<Constant> {
        match self.u8()? {
            CONST_I32_ZERO => Some(Box::new([Step::I32(0)])),
            CONST_I64_ZERO => Some(Box::new([Step::I64(0)])),
            CONST_I32 => Some(Box::new([Step::I32(self.u32()?)])),
            CONST_I64 => Some(Box::new([Step::I64(self.u64()?)])),
            CONST_F32 => Some(Box::new([Step::F32(self.u32()?)])),
            CONST_F64 => Some(Box::new([Step::F64(self.u64()?)])),
            CONST_STEPS => {
                let len = self.u32()? as usize;
                let mut steps = Vec::with_capacity(len);
                for _ in 0..len {
                    steps.push(self.step()?);
                }
                Some(steps.into_boxed_slice())
            }
            _ => None,
        }
    }

    fn step(&mut self) -> Option<Step> {
        match self.u8()? {
            0 => Some(Step::I32(self.u32()?)),
            1 => Some(Step::I64(self.u64()?)),
            2 => Some(Step::F32(self.u32()?)),
            3 => Some(Step::F64(self.u64()?)),
            4 => Some(Step::V128(self.u128()?)),
            5 => Some(Step::Global(self.u32()?)),
            6 => Some(Step::Func(self.u32()?)),
            7 => Some(Step::Null),
            8 => Some(Step::I32Add),
            9 => Some(Step::I32Sub),
            10 => Some(Step::I32Mul),
            11 => Some(Step::I64Add),
            12 => Some(Step::I64Sub),
            13 => Some(Step::I64Mul),
            _ => None,
        }
    }
}

fn decode_meta(bytes: &[u8], base_offset: usize, rest_len: usize) -> Option<(Meta, MappedMeta)> {
    let mut r = BinReader::new(bytes);
    let types_len = r.u32()? as usize;
    let imports_len = r.u32()? as usize;
    let funcs_len = r.u32()? as usize;
    let tables_len = r.u32()? as usize;
    let memories_len = r.u32()? as usize;
    let globals_len = r.u32()? as usize;
    let imported_funcs = r.u32()?;
    let imported_tables = r.u32()?;
    let imported_memories = r.u32()?;
    let imported_globals = r.u32()?;
    let exports_len = r.u32()? as usize;
    let data_len = r.u32()? as usize;
    let start_raw = r.u32()?;
    let start = (start_raw != u32::MAX).then_some(start_raw);

    let mut types = Vec::with_capacity(types_len);
    for _ in 0..types_len {
        let p_len = r.u32()? as usize;
        let r_len = r.u32()? as usize;
        let p_bytes = r.take(p_len)?;
        let r_bytes = r.take(r_len)?;
        let params: Box<[ValType]> = p_bytes
            .iter()
            .map(|&b| decode_val_type(b))
            .collect::<Option<_>>()?;
        let results: Box<[ValType]> = r_bytes
            .iter()
            .map(|&b| decode_val_type(b))
            .collect::<Option<_>>()?;
        types.push(FuncType::of(params, results));
    }

    let mut imports = Vec::with_capacity(imports_len);
    for _ in 0..imports_len {
        let module = r.string()?;
        let name = r.string()?;
        let ty = r.ext()?;
        imports.push(Import { module, name, ty });
    }

    let funcs_bytes = r.take(funcs_len.checked_mul(4)?)?;
    let funcs: Vec<u32> = funcs_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();

    let mut tables = Vec::with_capacity(tables_len);
    for _ in 0..tables_len {
        let min = r.u64()?;
        let has_max = r.u8()?;
        let max = match has_max {
            0 => None,
            1 => Some(r.u64()?),
            _ => return None,
        };
        tables.push(TableType::of(min, max));
    }

    let mut memories = Vec::with_capacity(memories_len);
    for _ in 0..memories_len {
        let min = r.u64()?;
        let flags = r.u8()?;
        if flags & !0b111 != 0 {
            return None;
        }
        let max = if flags & 1 != 0 { Some(r.u64()?) } else { None };
        let is_64 = flags & 2 != 0;
        let shared = flags & 4 != 0;
        memories.push(MemoryType::of(min, max, is_64, shared));
    }

    let globals_bytes = r.take(globals_len.checked_mul(2)?)?;
    let mut globals = Vec::with_capacity(globals_len);
    for pair in globals_bytes.as_chunks::<2>().0 {
        let ty = decode_val_type(pair[0])?;
        let mutable = match pair[1] {
            0 => false,
            1 => true,
            _ => return None,
        };
        globals.push(GlobalType::of(ty, mutable));
    }

    let mut exports = Vec::with_capacity(exports_len);
    for _ in 0..exports_len {
        let name = r.string()?;
        let place = r.ext()?;
        exports.push((name, place));
    }

    let mut data = Vec::with_capacity(data_len);
    for _ in 0..data_len {
        let active = match r.u8()? {
            0 => None,
            1 => {
                let mem = r.u32()?;
                let offset = r.constant()?;
                Some((mem, offset))
            }
            _ => return None,
        };
        let start_at = usize::try_from(r.u64()?).ok()?;
        let end_at = usize::try_from(r.u64()?).ok()?;
        if start_at > end_at || end_at > rest_len {
            return None;
        }
        data.push(Data {
            active,
            bytes: start_at..end_at,
        });
    }

    let starts_len = r.u32()? as usize;
    let starts_from = base_offset.checked_add(r.at)?;
    r.take(starts_len)?;
    let starts_range = starts_from..starts_from.checked_add(starts_len)?;

    let elems_len = r.u32()? as usize;
    let elems_from = base_offset.checked_add(r.at)?;
    r.take(elems_len)?;
    let elems_range = elems_from..elems_from.checked_add(elems_len)?;

    if r.at != bytes.len() {
        return None;
    }

    let mut meta = Meta::default();
    meta.types = types;
    meta.imports = imports;
    meta.funcs = funcs;
    meta.tables = tables;
    meta.memories = memories;
    meta.globals = globals;
    meta.imported_funcs = imported_funcs;
    meta.imported_tables = imported_tables;
    meta.imported_memories = imported_memories;
    meta.imported_globals = imported_globals;
    meta.exports = exports;
    meta.data = data;
    meta.start = start;

    let mapped = MappedMeta {
        whole: base_offset..base_offset.checked_add(bytes.len())?,
        starts: starts_range,
        elements: elems_range,
    };
    Some((meta, mapped))
}

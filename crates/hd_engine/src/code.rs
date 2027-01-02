//! A module that can run, its image on disk, and which code is of which
//! module.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::fs::File;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock, Weak};

use hd_base::SliceSort as _;

use crate::compile::meta::{Extern, Import, Meta};
use crate::compile::program::Program;
#[cfg(feature = "compiler")]
use crate::compile::{self, Code, Compiled};
use crate::compile::{FRAMED, INLINED, NO_LOC, NOWHERE};
use crate::layout::{Layout, is_beside, is_given};
use crate::os::Map;
use crate::rodata::{MappedRodata, Rodata};
#[cfg(feature = "compiler")]
use crate::rows::Writer;
use crate::rows::{Cursor, Rows};
use crate::types::{
    CCaller, ExportType, ExternType, FuncType, GlobalType, ImportType, TableType, Val,
};
use crate::vmctx::VmCtxLayout;
use crate::{Engine, Error, Result};

/// A compiled module.
#[derive(Clone)]
pub struct Module(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub engine: Engine,
    pub meta: Meta,
    pub layout: Layout,
    /// The module's program without its code.
    rest: Bytes,
    map: Map,
    /// Where in the mapping the code is, without its constants.
    code: Range<usize>,
    /// Where the constants after it end.
    end: usize,
    /// The tables that say what code is where, as an image has them.
    numbers: Bytes,
    /// Where each table starts in those, and where the last ends.
    tables: Starts,
    /// How often each part of the code ran, if it records that.
    records: Option<Map>,
    /// Compact `VmCtx` layout when this module uses native OS pointers instead
    /// of Wasm linear memory (`None` for linear-memory Wasm modules).
    pub vmctx_layout: Option<VmCtxLayout>,
    /// Where the bytes of the static data (`Meta::rodata`) are in `rest`.
    rodata: Range<usize>,
    /// Initial values for defined globals in a native-pointer module.
    pub native_globals: Box<[Val]>,
    /// Where C's functions are (`Meta::c_functions`), once an instance asked.
    c_functions: OnceLock<Box<[usize]>>,
}

/// The `VmCtx` layout of a module for the system's memory, and where the bytes
/// of its static data are in `rest`.
fn native_parts(meta: &Meta, end: i64, rest: &[u8]) -> Result<(Option<VmCtxLayout>, Range<usize>)> {
    if !meta.native_mem {
        return Ok((None, 0..0));
    }
    let (globals, tables) = (meta.globals.len(), meta.tables.len());
    let functions = meta.imported_funcs as usize;
    let vmctx_layout = if is_beside(end) {
        VmCtxLayout::beside(usize::try_from(end)?, globals, tables, functions)
    } else {
        let typed = meta.typed.map(|count| count as usize);
        VmCtxLayout::new(globals, tables, functions, typed)
    }
    .ok_or_else(|| Error::msg("native module VmCtx layout overflow"))?;
    let rodata = Program::of(rest)?.place(crate::compile::program::BYTES)?;
    if rodata.end > rest.len() {
        return Err(crate::compile::program::cut());
    }
    Ok((Some(vmctx_layout), rodata))
}

/// Export target in a [`NativeModuleSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeExport {
    /// Index in [`NativeModuleSpec::known`] (imports first, then defined).
    Func(u32),
    Table(u32),
    Global(u32),
}

/// Pre-linked native-pointer module specification (no Wasm linear memory, no
/// `BELOW = 2 GiB` guard reservation).
#[derive(Clone, Debug, Default)]
pub struct NativeModuleSpec {
    /// Machine code bytes (executable text plus any inline constants).
    pub image: Vec<u8>,
    /// Byte length of executable code inside `image` (`<= image.len()`).
    pub text: u32,
    /// Byte offset of each function in `image` (imports first, then defined).
    pub funcs: Vec<u32>,
    /// Byte offset of each host-callable entry stub (one per defined function
    /// in `known`).
    pub entries: Vec<u32>,
    /// `(pc_offset, trap_code)` entries for PC-indexed hardware trap decoding
    /// (`ud2` on x86-64). Sorted by `pc_offset` on load.
    pub traps: Box<[(u32, u8)]>,
    /// Immutable `.rodata` bytes and load-time 64-bit pointer fixups.
    pub rodata: Rodata,
    /// Host-visible function signatures `(func_idx, FuncType)`: imported
    /// functions `0..imported_funcs` first, then host-callable defined ones.
    pub known: Vec<(u32, FuncType)>,
    /// Module imports `(module_name, field_name, extern_type)` in order.
    pub imports: Vec<(String, String, ExternType)>,
    /// Defined tables (in addition to imported tables).
    pub tables: Vec<TableType>,
    /// Defined globals `(ty, initial_value)` (in addition to imported globals).
    pub globals: Vec<(GlobalType, Val)>,
    /// Named exports.
    pub exports: Vec<(String, NativeExport)>,
    /// Optional start function (index in `known`).
    pub start: Option<u32>,
}

/// The tables of a module, in their order: where each function's code is, that
/// of each entry, and the PC-indexed trap table, each of words.
const FUNCS: usize = 0;
const ENTRIES: usize = 1;
const TRAPS: usize = 2;
/// Then those that only a panic or a profile reads ([`Rows`]): what has a cold
/// part, the locations, what is in place of a call, where the bodies of those are
/// in the Wasm, and the frames. First come the indices of all, then the rows of
/// all. They stay in the image's mapping, as Wasmtime's and Go's `pclntab` do, so
/// a run that never stops reads no page of them.
const COLDS: usize = 3;
const LOCS: usize = 4;
const SITES: usize = 5;
const BODIES: usize = 6;
const FRAMES: usize = 7;
/// How many of those there are.
const CODED: usize = 5;
const TABLES: usize = 3 + 2 * CODED;
/// How many bytes a row of each has.
const WIDTHS: [usize; TABLES] = [4, 4, 8, 8, 8, 8, 8, 8, 1, 1, 1, 1, 1];

type Starts = [usize; TABLES + 1];

/// Where tables of so many rows start, in bytes, and where the last ends.
fn table_starts(counts: [usize; TABLES]) -> Option<Starts> {
    let mut out = [0usize; TABLES + 1];
    for (k, (rows, width)) in counts.into_iter().zip(WIDTHS).enumerate() {
        out[k + 1] = out[k].checked_add(rows.checked_mul(width)?)?;
    }
    Some(out)
}

/// The tables of a module that was just made, and where each starts: those of
/// words, then the others.
fn tables(
    funcs: &[u32],
    entries: &[u32],
    traps: &[(u32, u8)],
    coded: [(&[u8], &[u8]); CODED],
) -> Result<(Bytes, Starts)> {
    let words = funcs.iter().chain(entries).copied();
    let traps_of = traps.iter().flat_map(|&(at, trap)| [at, u32::from(trap)]);
    let mut numbers: Vec<u8> = words.chain(traps_of).flat_map(u32::to_le_bytes).collect();
    let mut counts = [0; TABLES];
    (counts[FUNCS], counts[ENTRIES], counts[TRAPS]) = (funcs.len(), entries.len(), traps.len());
    for (k, (index, _)) in coded.iter().enumerate() {
        counts[COLDS + k] = index.len() / WIDTHS[COLDS];
        numbers.extend(*index);
    }
    for (k, (_, bytes)) in coded.iter().enumerate() {
        counts[COLDS + CODED + k] = bytes.len();
        numbers.extend(*bytes);
    }
    let starts = table_starts(counts).ok_or_else(|| Error::msg("the module is too large"))?;
    Ok((Bytes::Own(numbers.into()), starts))
}

/// A row of two words, the first a place in the code.
type Row = [[u8; 4]; 2];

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
const MAGIC: u64 = u64::from_le_bytes(*b"hdengi10");

/// What an image starts with, each a little-endian word: the parts' lengths
/// say where they are, one after the other, and the code starts at a multiple of
/// [`CODE_ALIGN`].
#[derive(Clone, Copy, Default)]
struct Header {
    magic: u64,
    compatibility: u64,
    /// The end of the module's part of the heap (`Layout::end`).
    end: u64,
    rest: u64,
    places: u64,
    image: u64,
    text: u64,
    /// How many rows each table has.
    tables: [u64; TABLES],
}

const HEADER_WORDS: usize = 7 + TABLES;
const HEADER: usize = HEADER_WORDS * 8;

/// What the code's place in an image is a multiple of: the pages that `AArch64`'s
/// `adrp` counts in, and not those of the system that wrote the image. So an image
/// is as long on every system, and one with pages of 16 or 64 KiB runs it too: the
/// page that the code starts in is then executable with the tables before it, which
/// nothing writes. `ld -z noseparate-code` puts an ELF file's code beside its tables
/// alike.
const CODE_ALIGN: usize = 4096;

const OTHER: &str = "of another version or other options";

impl Header {
    fn words(&self) -> [u64; HEADER_WORDS] {
        let mut out = [0; HEADER_WORDS];
        out[..7].copy_from_slice(&[
            self.magic,
            self.compatibility,
            self.end,
            self.rest,
            self.places,
            self.image,
            self.text,
        ]);
        out[7..].copy_from_slice(&self.tables);
        out
    }

    fn read(bytes: &[u8]) -> Option<Header> {
        let words: &[[u8; 8]; HEADER_WORDS] = bytes.as_chunks().0.first_chunk()?;
        let word = |k: usize| u64::from_le_bytes(words[k]);
        Some(Header {
            magic: word(0),
            compatibility: word(1),
            end: word(2),
            rest: word(3),
            places: word(4),
            image: word(5),
            text: word(6),
            tables: std::array::from_fn(|k| word(7 + k)),
        })
    }

    /// Where the tables start, from the end of the places on, and where the last ends.
    fn tables(&self) -> Option<Starts> {
        let mut counts = [0; TABLES];
        for (count, rows) in counts.iter_mut().zip(self.tables) {
            *count = usize::try_from(rows).ok()?;
        }
        table_starts(counts)
    }

    /// Where the numbers, the module and the code start, and where all ends.
    fn places(&self) -> Option<[usize; 4]> {
        let rest = usize::try_from(self.places.checked_mul(4)?)
            .ok()?
            .checked_add(self.tables()?[TABLES])?
            .checked_next_multiple_of(4)?
            .checked_add(HEADER)?;
        let image = rest
            .checked_add(usize::try_from(self.rest).ok()?)?
            .checked_next_multiple_of(CODE_ALIGN)?;
        Some([
            HEADER,
            rest,
            image,
            image.checked_add(usize::try_from(self.image).ok()?)?,
        ])
    }
}

#[cfg(feature = "compiler")]
impl Module {
    /// Compiles `wasm`, which it checks if hd's own link did not write it for this engine.
    #[expect(unsafe_code, reason = "it runs the code of an image")]
    pub fn new(engine: &Engine, wasm: impl AsRef<[u8]>) -> Result<Module> {
        let image = engine.precompile_module(wasm.as_ref())?;
        // SAFETY: the image was made just now, for this engine.
        unsafe { Module::deserialize(engine, &image) }
    }

    /// The module of the words that the translation made of `program`, and of
    /// its places.
    pub(crate) fn of_words(
        engine: &Engine,
        program: &[u8],
        places: Box<[i32]>,
        parts: &[Vec<u32>],
    ) -> Result<Module> {
        let rest = program.to_vec();
        let meta = Meta::read(Program::of(&rest)?)?;
        let layout =
            Layout::new(&meta, places, 0).ok_or_else(|| Error::msg("the places are cut"))?;
        let code = compile::of_words(&meta, parts)?;
        let made = Compiled {
            rest,
            meta,
            layout,
            code,
        };
        Module::of_code(engine, made)
    }

    fn of_code(engine: &Engine, made: Compiled) -> Result<Module> {
        let Compiled {
            rest,
            meta,
            layout,
            code:
                Code {
                    image,
                    text,
                    funcs,
                    entries,
                    colds,
                    locs,
                    sites,
                    frames,
                    mut traps,
                },
        } = made;
        traps.sort_stable_by_key(|&(offset, _)| offset);
        let map = Map::from_bytes(&image)?;
        let mut coded: [Writer; CODED] = std::array::from_fn(|_| Writer::new());
        let mut bodies = BTreeMap::new();
        let [of_colds, of_locs, of_sites, of_bodies, of_frames] = &mut coded;
        for cold in &colds {
            of_colds.row(cold.offset)?.number(cold.func);
        }
        for loc in &locs {
            of_locs.row(loc.offset)?.location(loc.wasm);
        }
        for site in &sites {
            let row = of_sites.row(site.place)?.number(site.func);
            row.near().location(site.caller);
            bodies.insert(site.func, site.body);
        }
        for (func, body) in bodies {
            of_bodies.row(func)?.location(body);
        }
        for frame in &frames {
            of_frames.row(frame.offset)?.number(frame.size);
        }
        let coded = coded.each_ref().map(|of| (&of.index[..], &of.bytes[..]));
        let (numbers, tables) = tables(&funcs, &entries, &traps, coded)?;
        let (vmctx_layout, rodata) = native_parts(&meta, layout.end, &rest)?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            rest: Bytes::Own(rest.into()),
            map,
            code: 0..text as usize,
            end: image.len(),
            numbers,
            tables,
            records: None,
            vmctx_layout,
            rodata,
            native_globals: Box::default(),
            c_functions: OnceLock::new(),
        };
        Module::register(inner)
    }
}

impl Module {
    /// Constructs a native-pointer module from pre-linked machine code,
    /// function/entry offsets, sorted PC-indexed traps, and immutable `.rodata`
    /// with 64-bit load-time pointer fixups.
    ///
    /// Instantiating this module allocates a compact [`crate::VmCtx`] and a
    /// read-only `.rodata` mapping — never a linear-memory `Heap` or `BELOW`
    /// guard reservation.
    ///
    /// # Safety
    /// `spec.image` must contain valid executable machine code for the host
    /// architecture matching the declared signatures and calling convention.
    pub unsafe fn from_native(engine: &Engine, mut spec: NativeModuleSpec) -> Result<Module> {
        let text = spec.text as usize;
        if text > spec.image.len() {
            return Err(Error::msg("native module text exceeds image length"));
        }
        if spec.funcs.iter().any(|&off| off as usize > text)
            || spec.entries.iter().any(|&off| off as usize > text)
        {
            return Err(Error::msg("native module code offset exceeds text length"));
        }
        let mut meta = Meta {
            functions: u32::try_from(spec.funcs.len())?,
            ..Meta::default()
        };
        let mut imported_funcs = 0u32;
        let mut imported_tables = 0u32;
        let mut imported_globals = 0u32;
        for (module, name, ty) in spec.imports {
            let place = match ty {
                ExternType::Func(_) => {
                    let idx = imported_funcs;
                    imported_funcs += 1;
                    Extern::Func(idx)
                }
                ExternType::Table(table_ty) => {
                    let idx = imported_tables;
                    imported_tables += 1;
                    meta.tables.push(table_ty);
                    Extern::Table(idx)
                }
                ExternType::Global(global_ty) => {
                    let idx = imported_globals;
                    imported_globals += 1;
                    meta.globals.push(global_ty);
                    Extern::Global(idx)
                }
                ExternType::Memory(_) => {
                    return Err(Error::msg(
                        "native-pointer module cannot import a Wasm linear memory",
                    ));
                }
            };
            meta.imports.push(Import {
                module,
                name,
                ty: place,
            });
        }
        meta.imported_funcs = imported_funcs;
        meta.imported_tables = imported_tables;
        meta.imported_globals = imported_globals;
        meta.known = spec.known;
        if meta.known.len() < imported_funcs as usize {
            return Err(Error::msg(
                "native module `known` table is shorter than imported_funcs",
            ));
        }
        let defined_known = meta.known.len() - imported_funcs as usize;
        if spec.entries.len() != defined_known {
            return Err(Error::msg(
                "native module `entries` length does not match defined `known` functions",
            ));
        }
        let imported = std::iter::repeat_n(NOWHERE, imported_funcs as usize);
        spec.entries.splice(0..0, imported);
        for &(func, _) in &meta.known {
            if func >= meta.functions {
                return Err(Error::msg("native module `known` function out of range"));
            }
        }
        meta.tables.extend(spec.tables);
        let mut native_globals = Vec::with_capacity(spec.globals.len());
        for (ty, init) in spec.globals {
            if init.ty() != *ty.content() {
                return Err(Error::msg(
                    "native module global initial value has mismatched type",
                ));
            }
            meta.globals.push(ty);
            native_globals.push(init);
        }
        for (name, export) in spec.exports {
            let place = match export {
                NativeExport::Func(known) => {
                    if known as usize >= meta.known.len() {
                        return Err(Error::msg("native export function index out of range"));
                    }
                    Extern::Func(known)
                }
                NativeExport::Table(t) => {
                    if t as usize >= meta.tables.len() {
                        return Err(Error::msg("native export table index out of range"));
                    }
                    Extern::Table(t)
                }
                NativeExport::Global(g) => {
                    if g as usize >= meta.globals.len() {
                        return Err(Error::msg("native export global index out of range"));
                    }
                    Extern::Global(g)
                }
            };
            meta.exports.push((name, place));
        }
        if let Some(start) = spec.start
            && start as usize >= meta.known.len()
        {
            return Err(Error::msg("native module start function out of range"));
        }
        meta.start = spec.start;
        (meta.rodata, _) = spec.rodata.shape()?;
        meta.rodata_fixups = std::mem::take(&mut spec.rodata.fixups);

        let vmctx_layout = VmCtxLayout::new(
            meta.globals.len(),
            meta.tables.len(),
            meta.imported_funcs as usize,
            None,
        )
        .ok_or_else(|| Error::msg("native module VmCtx layout overflow"))?;

        spec.traps.sort_stable_by_key(|&(offset, _)| offset);
        let map = Map::from_bytes(&spec.image)?;
        let (numbers, tables) =
            tables(&spec.funcs, &spec.entries, &spec.traps, Default::default())?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout: Layout::default(),
            rodata: 0..spec.rodata.bytes.len(),
            rest: Bytes::Own(spec.rodata.bytes),
            map,
            code: 0..text,
            end: spec.image.len(),
            numbers,
            tables,
            records: None,
            vmctx_layout: Some(vmctx_layout),
            native_globals: native_globals.into_boxed_slice(),
            c_functions: OnceLock::new(),
        };
        Module::register(inner)
    }

    /// Returns the compact [`VmCtxLayout`] if this is a native-pointer module.
    #[must_use]
    pub fn vmctx_layout(&self) -> Option<&VmCtxLayout> {
        self.0.vmctx_layout.as_ref()
    }

    /// Whether this module uses direct 64-bit native OS pointers rather than
    /// Wasm linear memory.
    #[must_use]
    pub fn is_native_mem(&self) -> bool {
        self.0.vmctx_layout.is_some()
    }
    /// Makes the code run and known.
    fn register(mut inner: Inner) -> Result<Module> {
        if let Some(dir) = &inner.engine.0.config.records {
            inner.records = Some(record_in(dir, inner.layout.counts())?);
        }
        inner
            .map
            .make_executable(inner.code.start, inner.end - inner.code.start)?;
        #[cfg(feature = "compiler")]
        if let Some(profiler) = inner.engine.0.config.profiler {
            let colds = inner.coded(COLDS).each(Cursor::number);
            let colds: Vec<Row> = (colds.iter())
                .map(|&(at, func)| [at, func].map(u32::to_le_bytes))
                .collect();
            let loaded = crate::Loaded {
                code: inner.machine_code(),
                entries: inner.entries(),
                funcs: inner.funcs(),
                colds: &colds,
                names: crate::compile::program::Program::of(inner.rest())?.names()?,
            };
            profiler(&loaded).map_err(Error::msg)?;
        }
        let base = inner.map.first() as usize;
        let code = base + inner.code.start..base + inner.code.end;
        let module = Arc::new(inner);
        let mut registry = registry().write().unwrap_or_else(PoisonError::into_inner);
        registry.insert(code.end, (code.start, Arc::downgrade(&module)));
        Ok(Module(module))
    }

    /// The module as bytes that [`Module::deserialize`] takes.
    #[cfg(feature = "compiler")]
    pub fn serialize(&self) -> Result<Vec<u8>> {
        let inner = &*self.0;
        if inner.vmctx_layout.is_some() && !inner.meta.native_mem {
            return Err(Error::msg(
                "synthetic native-pointer module serialization is not supported",
            ));
        }
        let count = |n: usize| n as u64;
        let header = Header {
            magic: MAGIC,
            compatibility: inner.engine.compatibility(),
            end: inner.layout.end.cast_unsigned(),
            rest: count(inner.rest().len()),
            places: count(inner.layout.places.len()),
            image: count(inner.end - inner.code.start),
            text: count(inner.code.len()),
            tables: std::array::from_fn(|k| {
                count((inner.tables[k + 1] - inner.tables[k]) / WIDTHS[k])
            }),
        };
        let starts = header
            .places()
            .ok_or_else(|| Error::msg("the module is too large"))?;
        let mut out = Vec::with_capacity(starts[3]);
        out.extend(header.words().iter().flat_map(|word| word.to_le_bytes()));
        let places = inner.layout.places.iter();
        out.extend(places.flat_map(|place| place.to_le_bytes()));
        out.extend(&inner.bytes(&inner.numbers)[..inner.tables[TABLES]]);
        out.resize(starts[1], 0);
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
        // Before the copy, as a caller may try the next engine.
        if Header::read(bytes).is_some_and(|of| of.compatibility != engine.compatibility()) {
            return Err(Error::msg(format!("the image is {OTHER}")));
        }
        let map = Map::from_bytes(bytes)?;
        Module::of_image(engine, map, bytes.len())
    }

    /// The module of an image file, whose code is read as it runs.
    ///
    /// # Safety
    /// As [`Module::deserialize`], and nothing changes the file while the
    /// module lives.
    pub unsafe fn deserialize_open_file(engine: &Engine, file: File) -> Result<Module> {
        let length = usize::try_from(file.metadata()?.len())?;
        // SAFETY: caller's contract.
        unsafe { Module::deserialize_open_file_at(engine, file, 0, length) }
    }

    /// The module of an image embedded at page-aligned `offset` with `length`
    /// bytes in `file`, mapped directly without copying.
    ///
    /// # Safety
    /// As [`Module::deserialize_open_file`], for bytes `[offset..offset + length)`.
    #[expect(clippy::needless_pass_by_value, reason = "the module maps it")]
    pub unsafe fn deserialize_open_file_at(
        engine: &Engine,
        file: File,
        offset: u64,
        length: usize,
    ) -> Result<Module> {
        let file_len = file.metadata()?.len();
        let end = offset
            .checked_add(u64::try_from(length)?)
            .filter(|&end| end <= file_len)
            .ok_or_else(|| Error::msg("the image is cut"))?;
        let _ = end;
        if length < HEADER {
            return Err(Error::msg("the image is cut"));
        }
        Module::of_image(engine, Map::file_range(&file, offset, length)?, length)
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
            return Err(refuse(OTHER));
        }
        // Something else may follow the image.
        let starts = header
            .places()
            .filter(|starts| starts[3] <= length && header.text <= header.image);
        let [numbers, rest, code, end] = starts.ok_or_else(|| refuse("cut"))?;
        let part_end = header.end.cast_signed();
        if is_beside(part_end) && !is_given(part_end) {
            return Err(refuse(
                "of a module that shares another's memory, whose place is another process's",
            ));
        }
        let tables = header.tables().ok_or_else(|| refuse("cut"))?;
        let numbers = numbers..numbers + header.places as usize * 4;
        let places = bytes[numbers.clone()].as_chunks().0;
        let places = places
            .iter()
            .map(|word| i32::from_le_bytes(*word))
            .collect();
        let numbers = numbers.end..rest;
        let rest = rest..rest + header.rest as usize;
        let meta = Meta::read(Program::of(&bytes[rest.clone()])?)?;
        let layout = Layout::new(&meta, places, part_end).ok_or_else(|| refuse("cut"))?;
        let (vmctx_layout, rodata) = native_parts(&meta, part_end, &bytes[rest.clone()])?;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            rest: Bytes::Mapped(rest),
            map,
            code: code..code + header.text as usize,
            end,
            numbers: Bytes::Mapped(numbers),
            tables,
            records: None,
            vmctx_layout,
            rodata,
            native_globals: Box::default(),
            c_functions: OnceLock::new(),
        };
        Module::register(inner)
    }

    pub fn imports(&self) -> impl ExactSizeIterator<Item = ImportType<'_>> + '_ {
        let meta = &self.0.meta;
        meta.imports.iter().map(|import| ImportType {
            module: &import.module,
            name: &import.name,
            ty: meta.extern_type(import.ty),
            c_caller: self.0.c_caller(import.ty),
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

    fn bytes<'a>(&'a self, of: &'a Bytes) -> &'a [u8] {
        match of {
            Bytes::Own(bytes) => bytes,
            // SAFETY: the mapping holds the range, to read, as long as `self`.
            Bytes::Mapped(range) => unsafe {
                std::slice::from_raw_parts(self.map.first().add(range.start), range.len())
            },
        }
    }

    /// The static data of a program for the system's memory, in a mapping of its own.
    pub fn map_rodata(&self) -> Result<MappedRodata> {
        let bytes = &self.rest()[self.rodata.clone()];
        let functions = |func| self.function_addr(func);
        let meta = &self.meta;
        let own = meta.rodata_fixups.iter().copied();
        // A module that its parts made has no linked program.
        let linked = Program::of(self.rest()).ok();
        let linked = linked.map(crate::compile::meta::fixups).transpose()?;
        (meta.rodata).instantiate(bytes, own.chain(linked.into_iter().flatten()), functions)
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

    /// The bytes of table `at`.
    fn table(&self, at: usize) -> &[u8] {
        &self.bytes(&self.numbers)[self.tables[at]..self.tables[at + 1]]
    }

    /// The table `at` of those that only a panic or a profile reads.
    fn coded(&self, at: usize) -> Rows<'_> {
        Rows {
            index: self.table(at).as_chunks().0.as_chunks().0,
            bytes: self.table(at + CODED),
        }
    }

    /// Where the code of each function starts.
    pub fn funcs(&self) -> &[[u8; 4]] {
        self.table(FUNCS).as_chunks().0
    }

    /// Where the entry of each function that the outside knows starts, by number
    /// (`Meta::known`), or [`NOWHERE`] for an import that has none.
    pub fn entries(&self) -> &[[u8; 4]] {
        self.table(ENTRIES).as_chunks().0
    }

    /// The offset of each instruction that stops a native program, in order, and its
    /// trap: what `lib/std/rt/trap.hd` looks in.
    pub fn traps(&self) -> &[Row] {
        self.table(TRAPS).as_chunks().0.as_chunks().0
    }

    /// Base address of executable machine code for this module.
    pub fn code_base(&self) -> usize {
        self.address(0) as usize
    }

    /// The address of each of C's functions that the code calls.
    ///
    /// cost: a lookup by name of each, once for all of the module's instances.
    pub fn c_functions(&self) -> &[usize] {
        self.c_functions.get_or_init(|| {
            let names = self.meta.c_functions.iter();
            names.map(|name| crate::os::c_function(name)).collect()
        })
    }

    /// The code of a function, or of an import's way to the host.
    pub fn function(&self, func: u32) -> *const u8 {
        self.address(u32::from_le_bytes(self.funcs()[func as usize]) as usize)
    }

    /// Bounds-checked live 64-bit code address of function `func` (for `.rodata`
    /// load-time fixups).
    pub fn function_addr(&self, func: u32) -> Result<u64> {
        let slot = self.funcs().get(func as usize).ok_or_else(|| {
            Error::msg(format!(
                "rodata fixup references out-of-range function {func}"
            ))
        })?;
        Ok(self.address(u32::from_le_bytes(*slot) as usize) as u64)
    }

    /// The code by which the host calls the function at the place `known`, no
    /// import, and that function's own.
    pub fn entry(&self, known: u32) -> (*const u8, *const u8) {
        let entry = self.entries()[known as usize];
        let (func, _) = self.meta.known[known as usize];
        (
            self.address(u32::from_le_bytes(entry) as usize),
            self.function(func),
        )
    }

    /// What calls the import at `place` if it is a method of a C library.
    fn c_caller(&self, place: Extern) -> Option<CCaller> {
        let Extern::Func(known) = place else {
            return None;
        };
        let entry = u32::from_le_bytes(self.entries()[known as usize]);
        // SAFETY: the translation makes the entry of an import with this type
        // (`selfhost/src/qbe/provider.hd`), and of no other import.
        (entry != NOWHERE).then(|| unsafe {
            std::mem::transmute::<*const u8, CCaller>(self.address(entry as usize))
        })
    }

    /// Which code is at `pc`. None for that of an import or an entry.
    pub fn place(&self, pc: usize) -> Option<Place> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let cold = self.coded(COLDS).last_at(offset, Cursor::number);
        let (func, start) = if let Some((start, func)) = cold {
            (func as usize, start)
        } else {
            let own = self.meta.imported_funcs as usize;
            // The functions are in the order of their indices, the
            // imports' and the entries' code before them.
            let funcs = &self.funcs()[own..];
            let after = funcs.partition_point(|at| u32::from_le_bytes(*at) <= offset);
            let func = after.checked_sub(1)?;
            (own + func, u32::from_le_bytes(funcs[func]))
        };
        let loc = self.location(offset, start);
        Some(Place {
            func: u32::try_from(func).ok()?,
            offset: loc
                .map(|(_, wasm)| wasm & !FRAMED)
                .filter(|wasm| *wasm != NO_LOC),
        })
    }

    /// The location of the code at `offset`, whose function starts at `start`, and
    /// where its code starts.
    fn location(&self, offset: u32, start: u32) -> Option<(u32, u32)> {
        let found = self.coded(LOCS).last_at(offset, Cursor::location);
        found.filter(|(at, _)| *at >= start)
    }

    /// Where the return address of the code at `pc` is, which may be of a
    /// function, an import or an entry.
    pub fn returns(&self, pc: usize) -> Option<Return<'_>> {
        let offset = u32::try_from(pc.checked_sub(self.address(0) as usize)?).ok()?;
        let (start, size) = self.coded(FRAMES).last_at(offset, Cursor::number)?;
        let loc = self.location(offset, start);
        if loc.is_some_and(|(_, wasm)| wasm & FRAMED != 0) {
            return Some(Return::Framed(size));
        }
        let from = loc.map_or(start, |(at, _)| at);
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
        let (place, (func, caller)) = self.coded(SITES).last_at(offset, |of| {
            let func = of.number();
            of.near();
            (func, of.location())
        })?;
        let (_, body) = self.coded(BODIES).last_at(func, Cursor::location)?;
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

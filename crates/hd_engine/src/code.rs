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
#[cfg(feature = "compiler")]
use sha2::{Digest as _, Sha256};

#[cfg(feature = "compiler")]
use crate::CodeStore;
use crate::compile::meta::{Extern, Import, Meta};
use crate::compile::program::Program;
#[cfg(feature = "compiler")]
use crate::compile::units::Units;
#[cfg(feature = "compiler")]
use crate::compile::{self, Code, Compiled};
use crate::compile::{FRAMED, INLINED, NO_LOC, SITE_WORDS};
use crate::layout::{Layout, is_beside, is_given};
use crate::os::Map;
use crate::rodata::{Rodata, Shape, Statics};
use crate::types::{ExportType, ExternType, FuncType, GlobalType, ImportType, TableType, Val};
use crate::vmctx::VmCtxLayout;
use crate::{Engine, Error, Result};

/// A compiled module.
#[derive(Clone)]
pub struct Module(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub engine: Engine,
    pub meta: Meta,
    pub layout: Layout,
    /// Where in the mapping the module's program is, without its code.
    rest: Range<usize>,
    map: Map,
    /// Where in the mapping the code is, without its constants.
    code: Range<usize>,
    /// Where the constants after it end.
    end: usize,
    /// Where the tables are that say what code is where.
    numbers: Range<usize>,
    /// Where each table starts in those, in words, and where the last ends.
    tables: [usize; 8],
    /// How often each part of the code ran, if it records that.
    records: Option<Map>,
    /// Compact `VmCtx` layout when this module uses native OS pointers instead
    /// of Wasm linear memory (`None` for linear-memory Wasm modules).
    pub vmctx_layout: Option<VmCtxLayout>,
    /// Where the bytes of the static data (`Meta::rodata`) are, whose constant part
    /// the code names.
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
    // The code comes after `rest`, at a multiple of 16.
    let apart = rest.len().checked_sub(rodata.start);
    let is_even = apart.is_some_and(|apart| apart.is_multiple_of(16));
    if rodata.end > rest.len() || rodata.len() < meta.rodata.stored() || !is_even {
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

/// The tables of a module: where each function's code is, that of each entry,
/// what has a cold part, the locations, what is in place of a call, the frames,
/// and the PC-indexed trap table. They stay in the image's mapping, as
/// Wasmtime's and Go's `pclntab` do, so a run that never stops reads no page
/// of them.
const FUNCS: usize = 0;
const ENTRIES: usize = 1;
const COLDS: usize = 2;
const LOCS: usize = 3;
const SITES: usize = 4;
const FRAMES: usize = 5;
const TRAPS: usize = 6;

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
fn table_starts([funcs, entries, colds, locs, sites, frames, traps]: [usize; 7]) -> [usize; 8] {
    let words = [
        funcs,
        entries,
        2 * colds,
        2 * locs,
        SITE_WORDS * sites,
        2 * frames,
        2 * traps,
    ];
    let mut out = [0; 8];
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
const MAGIC: u64 = u64::from_le_bytes(*b"hdengin9");

/// What an image starts with, each a little-endian word: the parts' lengths
/// say where they are, one after the other, and the code starts at a multiple of
/// [`CODE_ALIGN`]. The module ends there, so that how far its static data is from
/// the code depends on nothing else.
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
    traps: u64,
}

const HEADER: usize = 14 * 8;

/// What the code's place in an image is a multiple of: the pages that `AArch64`'s
/// `adrp` counts in, and not those of the system that wrote the image. So an image
/// is as long on every system, and one with pages of 16 or 64 KiB runs it too: the
/// page that the code starts in is then executable with the tables before it, which
/// nothing writes. `ld -z noseparate-code` puts an ELF file's code beside its tables
/// alike.
const CODE_ALIGN: usize = 4096;

const OTHER: &str = "of another version or other options";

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
            self.traps,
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
            traps: word(13)?,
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
            .checked_add(self.sites.checked_mul(SITE_WORDS as u64)?)?
            .checked_add(self.frames.checked_mul(2)?)?
            .checked_add(self.traps.checked_mul(2)?)?;
        let rest = usize::try_from(self.rest).ok()?;
        let image = usize::try_from(numbers.checked_mul(4)?)
            .ok()?
            .checked_add(HEADER)?
            .checked_add(rest)?
            .checked_next_multiple_of(CODE_ALIGN)?;
        Some([
            HEADER,
            image - rest,
            image,
            image.checked_add(usize::try_from(self.image).ok()?)?,
        ])
    }
}

#[cfg(feature = "compiler")]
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
        let store = store.map(|store| Units {
            store,
            engine: engine.compatibility(),
            // A module that one engine takes, another may refuse.
            module: Sha256::new_with_prefix([engine.0.config.options.linked.into()])
                .chain_update(wasm)
                .finalize()
                .into(),
        });
        let made = compile::compile(wasm, engine.0.config.options, store)?;
        Module::of_code(engine, made)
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
        let code = compile::of_words(&meta, &rest, parts)?;
        let made = Compiled { rest, layout, code };
        Module::of_code(engine, made)
    }

    fn of_code(engine: &Engine, made: Compiled) -> Result<Module> {
        let image = image_of(engine, made)?;
        Module::of_image(engine, Map::from_bytes(&image)?, image.len())
    }
}

/// The image of a module.
#[cfg(feature = "compiler")]
fn image_of(engine: &Engine, made: Compiled) -> Result<Vec<u8>> {
    let Compiled { rest, layout, code } = made;
    let Code {
        image,
        text,
        funcs,
        entries,
        colds,
        locs,
        sites,
        frames,
        mut traps,
    } = code;
    traps.sort_stable_by_key(|&(offset, _)| offset);
    let count = |n: usize| n as u64;
    let header = Header {
        magic: MAGIC,
        compatibility: engine.compatibility(),
        end: layout.end.cast_unsigned(),
        rest: count(rest.len()),
        places: count(layout.places.len()),
        funcs: count(funcs.len()),
        entries: count(entries.len()),
        colds: count(colds.len()),
        locs: count(locs.len()),
        sites: count(sites.len()),
        image: count(image.len()),
        text: u64::from(text),
        frames: count(frames.len()),
        traps: count(traps.len()),
    };
    let [_, from, code, end] = header
        .places()
        .ok_or_else(|| Error::msg("the module is too large"))?;
    let mut out = Vec::with_capacity(end);
    out.extend(header.words().iter().flat_map(|word| word.to_le_bytes()));
    out.extend(layout.places.iter().flat_map(|place| place.to_le_bytes()));
    out.extend(
        (funcs.iter().chain(&entries).copied())
            .chain(colds.iter().flat_map(|cold| [cold.offset, cold.func]))
            .chain(locs.iter().flat_map(|loc| [loc.offset, loc.wasm]))
            .chain(sites.iter().flat_map(|site| site.words()))
            .chain(frames.iter().flat_map(|f| [f.offset, f.size]))
            .chain(traps.iter().flat_map(|&(off, code)| [off, u32::from(code)]))
            .flat_map(u32::to_le_bytes),
    );
    out.resize(from, 0);
    out.extend(rest);
    debug_assert_eq!(out.len(), code);
    out.extend(image);
    Ok(out)
}

impl Module {
    /// Constructs a native-pointer module from pre-linked machine code,
    /// function/entry offsets, sorted PC-indexed traps, and static data that no code
    /// writes, which is mapped before the code.
    ///
    /// Instantiating this module allocates a compact [`crate::VmCtx`], never a
    /// linear-memory `Heap` or `BELOW` guard reservation.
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
        meta.rodata = Shape::of(&spec.rodata)?;

        let vmctx_layout = VmCtxLayout::new(
            meta.globals.len(),
            meta.tables.len(),
            meta.imported_funcs as usize,
            None,
        )
        .ok_or_else(|| Error::msg("native module VmCtx layout overflow"))?;

        spec.traps.sort_stable_by_key(|&(offset, _)| offset);
        let tables = table_starts([
            spec.funcs.len(),
            spec.entries.len(),
            0,
            0,
            0,
            0,
            spec.traps.len(),
        ]);
        // As in an image: the tables, the static data, and the code.
        let traps = spec.traps.iter();
        let mut bytes: Vec<u8> = (spec.funcs.iter().chain(&spec.entries).copied())
            .chain(traps.flat_map(|&(off, code)| [off, u32::from(code)]))
            .flat_map(u32::to_le_bytes)
            .collect();
        let (numbers, size) = (0..bytes.len(), spec.rodata.bytes.len());
        let room = size.next_multiple_of(16);
        let code = (bytes.len() + room).next_multiple_of(CODE_ALIGN);
        let rodata = code - room..code - room + size;
        bytes.resize(code, 0);
        bytes[rodata.clone()].copy_from_slice(&spec.rodata.bytes);
        bytes.extend(&spec.image);
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout: Layout::default(),
            rest: 0..0,
            map: Map::from_bytes(&bytes)?,
            code: code..code + text,
            end: bytes.len(),
            numbers,
            tables,
            records: None,
            vmctx_layout: Some(vmctx_layout),
            rodata,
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
        // The last of its pages may be the code's first.
        let constant = inner.meta.rodata.constant();
        if constant > 0 {
            let function = |number| inner.function_addr(number);
            inner.map.patch(inner.rodata.start, constant, |data| {
                (inner.meta.rodata).settle(data, inner.constants(), function)
            })?;
        }
        inner
            .map
            .make_executable(inner.code.start, inner.end - inner.code.start)?;
        #[cfg(feature = "compiler")]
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
    #[cfg(feature = "compiler")]
    pub fn serialize(&self) -> Result<Vec<u8>> {
        let inner = &*self.0;
        if inner.vmctx_layout.is_some() && !inner.meta.native_mem {
            return Err(Error::msg(
                "synthetic native-pointer module serialization is not supported",
            ));
        }
        // SAFETY: the mapping holds as many bytes, to read.
        let bytes = unsafe { std::slice::from_raw_parts(inner.map.first(), inner.end) };
        let mut out = bytes.to_vec();
        (inner.meta.rodata).unsettle(&mut out[inner.rodata.clone()]);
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
        Module::of_other(engine, Map::from_bytes(bytes)?, bytes.len())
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
        Module::of_other(engine, Map::file_range(&file, offset, length)?, length)
    }

    /// # Safety
    /// As [`Module::deserialize_open_file`].
    pub unsafe fn deserialize_file(engine: &Engine, path: impl AsRef<Path>) -> Result<Module> {
        // SAFETY: the caller's promise.
        unsafe { Module::deserialize_open_file(engine, File::open(path)?) }
    }

    /// The module of an image that another process may have made.
    fn of_other(engine: &Engine, map: Map, length: usize) -> Result<Module> {
        // SAFETY: the mapping holds as many bytes, which only it has.
        let bytes = unsafe { std::slice::from_raw_parts(map.first().cast_const(), length) };
        let end = Header::read(bytes).map_or(0, |header| header.end.cast_signed());
        if is_beside(end) && !is_given(end) {
            return Err(Error::msg(
                "the image is of a module that shares another's memory, whose place is another \
                 process's",
            ));
        }
        Module::of_image(engine, map, length)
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
        let tables = table_starts(
            [
                header.funcs,
                header.entries,
                header.colds,
                header.locs,
                header.sites,
                header.frames,
                header.traps,
            ]
            .map(|rows| rows as usize),
        );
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
        let rodata = rest.start + rodata.start..rest.start + rodata.end;
        let inner = Inner {
            engine: engine.clone(),
            meta,
            layout,
            rest,
            map,
            code: code..code + header.text as usize,
            end,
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

    fn bytes(&self, range: &Range<usize>) -> &[u8] {
        // SAFETY: the mapping holds the range, to read, as long as `self`.
        unsafe { std::slice::from_raw_parts(self.map.first().add(range.start), range.len()) }
    }

    /// The address of the static data that never changes.
    fn constants(&self) -> u64 {
        self.map.first() as u64 + self.rodata.start as u64
    }

    /// The static data of a new instance.
    pub fn statics(&self) -> Result<Statics> {
        let function = |number| self.function_addr(number);
        (self.meta.rodata).instantiate(self.bytes(&self.rodata), self.constants(), function)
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

    /// Where the entry of each function that the host calls starts, by number
    /// (`Meta::known`).
    pub fn entries(&self) -> &[[u8; 4]] {
        self.rows::<1>(ENTRIES).as_flattened()
    }

    /// Where the cold part of a function starts, and which function's it is.
    pub fn colds(&self) -> &[Row<2>] {
        self.rows(COLDS)
    }

    /// Sorted `(pc_offset, trap_code)` rows for PC-indexed hardware trap
    /// decoding (`ud2` on x86-64).
    pub fn traps(&self) -> &[Row<2>] {
        self.rows(TRAPS)
    }

    /// Base address of executable machine code for this module.
    pub fn code_base(&self) -> usize {
        self.address(0) as usize
    }

    /// Byte length of executable machine code for this module.
    pub fn code_len(&self) -> usize {
        self.code.len()
    }

    /// Decodes a PC-indexed hardware trap at `pc` in O(log traps).
    pub fn trap_at(&self, pc: usize) -> Option<u64> {
        let offset = u32::try_from(pc.checked_sub(self.code_base())?).ok()?;
        crate::trap::lookup_trap_rows(self.traps(), offset)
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
        let entry = self.entries()[(known - self.meta.imported_funcs) as usize];
        let (func, _) = self.meta.known[known as usize];
        (
            self.address(u32::from_le_bytes(entry) as usize),
            self.function(func),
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

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::Trap;

    #[test]
    fn trap_table_persists_across_hdengin9_serialize_roundtrip() -> Result<()> {
        let engine = Engine::default();
        let wasm = [
            0x00, 0x61, 0x73, 0x6d, // \0asm
            0x01, 0x00, 0x00, 0x00, // version 1
            0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type () -> ()
            0x03, 0x02, 0x01, 0x00, // func 0: type 0
            0x07, 0x05, 0x01, 0x01, b'f', 0x00, 0x00, // export "f"
            0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b, // code: end
        ];
        let mut compiled = compile::compile(&wasm, engine.0.config.options, None)?;
        // Attach an unsorted trap table; `of_code` must sort and persist it.
        compiled.code.traps = Box::from([
            (12, Trap::NullReference as u8),
            (4, Trap::IntegerDivisionByZero as u8),
            (8, Trap::IntegerOverflow as u8),
        ]);
        let module = Module::of_code(&engine, compiled)?;
        let bytes = module.serialize()?;
        assert_eq!(&bytes[0..8], b"hdengin9");

        // SAFETY: `bytes` was just produced by `Module::serialize` for `engine`.
        let loaded = unsafe { Module::deserialize(&engine, &bytes)? };
        let base = loaded.0.code_base();
        assert_eq!(loaded.0.traps().len(), 3);
        assert_eq!(
            loaded.0.trap_at(base + 4),
            Some(Trap::IntegerDivisionByZero as u64)
        );
        assert_eq!(
            loaded.0.trap_at(base + 8),
            Some(Trap::IntegerOverflow as u64)
        );
        assert_eq!(
            loaded.0.trap_at(base + 12),
            Some(Trap::NullReference as u64)
        );
        assert_eq!(loaded.0.trap_at(base + 6), None);
        assert_eq!(loaded.0.trap_at(base.wrapping_sub(4)), None);
        Ok(())
    }
}

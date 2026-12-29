//! QBE as a library: some functions, as words, to machine code
//! (`vendor/qbe/qbe.h`).
#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_int};

use crate::{Error, Result};

#[repr(C)]
struct Sym {
    name: *const c_char,
    id: u32,
    section: u32,
    global: u32,
    frame: u32,
    offset: u64,
    size: u64,
}

#[repr(C)]
struct Rel {
    offset: u64,
    add: i64,
    sym: u32,
    section: u16,
    kind: u16,
}

/// Code from an offset on, and the location in the Wasm that it is of, with
/// [`FRAMED`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Loc {
    pub offset: u32,
    pub wasm: u32,
}

/// A bit of [`Loc::wasm`], for code of a function that has made its frame.
pub const FRAMED: u32 = 0x8000_0000;
/// The rest of [`Loc::wasm`] of code that has no location.
pub const NO_LOC: u32 = 0x7FFF_FFFF;

/// A place where a function's body is instead of a call of it. The locations
/// of its instructions are numbers of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    /// The number of its first byte.
    pub place: u32,
    /// Where that byte is in the Wasm.
    pub body: u32,
    /// The function.
    pub func: u32,
    /// The location of the call.
    pub caller: u32,
}

/// The least number of an instruction in place of a call (`INLINED` in
/// `selfhost/src/qbe/func.hd`).
pub const INLINED: u32 = 0x1000_0000;

impl Site {
    pub const WORDS: usize = 4;

    pub fn all(words: &[u32]) -> Vec<Site> {
        let of = |&[place, body, func, caller]: &[u32; Site::WORDS]| Site {
            place,
            body,
            func,
            caller,
        };
        words.as_chunks().0.iter().map(of).collect()
    }

    pub fn words(self) -> [u32; Site::WORDS] {
        [self.place, self.body, self.func, self.caller]
    }
}

const SECTIONS: usize = 6;
pub const UNDEFINED: u32 = 0;
pub const TEXT: u32 = 1;
pub const RODATA: u32 = 2;
/// Code that seldom runs: blocks that end in a trap, or that never ran.
pub const COLD: u32 = 5;
/// The relocations of a call and of an address relative to the code, which
/// are the same once every symbol is in one image.
const PC32: u16 = 4;
const PLT32: u16 = 5;

#[repr(C)]
struct Obj {
    section: [*const u8; SECTIONS],
    size: [u64; SECTIONS],
    align: [u32; SECTIONS],
    sym: *const Sym,
    rel: *const Rel,
    loc: *const Loc,
    syms: usize,
    rels: usize,
    locs: usize,
    cold_loc: *const Loc,
    cold_locs: usize,
}

unsafe extern "C" {
    fn qbe_compile_words(
        target: *const c_char,
        il: *const u32,
        count: usize,
        obj: *mut Obj,
    ) -> c_int;
    fn qbe_error() -> *const c_char;
    fn qbe_done();
}

/// A symbol's number, and its place. One that is not global is a constant, or
/// in [`COLD`] the part there of the function with this number.
pub struct Symbol {
    pub id: u32,
    pub global: bool,
    pub section: u32,
    pub offset: u32,
    /// How far a function's return address is from its stack pointer in the
    /// code that is [`FRAMED`].
    pub frame: u32,
}

/// Four bytes of the text, or of [`COLD`], at `offset` that hold a symbol's
/// address plus `add`, relative to their own.
#[derive(Clone, Copy)]
pub struct Relocation {
    pub cold: bool,
    pub offset: u32,
    pub add: i32,
    pub symbol: u32,
}

/// The code of one call.
#[derive(Default)]
pub struct Object {
    pub text: Vec<u8>,
    pub cold: Vec<u8>,
    pub rodata: Vec<u8>,
    pub symbols: Vec<Symbol>,
    pub relocations: Vec<Relocation>,
    pub locs: Vec<Loc>,
    /// Of the code in `cold`.
    pub cold_locs: Vec<Loc>,
    /// The bodies in place of calls, by place, and how many bytes they are.
    pub sites: Vec<Site>,
    pub places: u32,
}

/// Frees what QBE keeps for the thread that it is on, as the thread ends.
struct Done;

impl Drop for Done {
    fn drop(&mut self) {
        // SAFETY: no result of QBE outlives `compile`.
        unsafe { qbe_done() }
    }
}

thread_local! {
    static DONE: Done = const { Done };
}

/// Compiles the functions of `il`.
pub fn compile(il: &[u32]) -> Result<Object> {
    DONE.with(|_| ());
    let mut obj = std::mem::MaybeUninit::<Obj>::uninit();
    // SAFETY: the words and their number are of one slice, and QBE fills `obj` if it returns 0.
    let obj = unsafe {
        if qbe_compile_words(
            c"amd64_sysv".as_ptr(),
            il.as_ptr(),
            il.len(),
            obj.as_mut_ptr(),
        ) != 0
        {
            let why = CStr::from_ptr(qbe_error()).to_string_lossy();
            return Err(Error::msg(format!("QBE refused a function: {why}")));
        }
        obj.assume_init()
    };
    // SAFETY: each array is of its length, or null and empty, until the
    // thread's next call.
    unsafe {
        let section = |k: u32| slice(obj.section[k as usize], obj.size[k as usize] as usize);
        let small = |k: u64| u32::try_from(k).map_err(crate::compile::meta::bad);
        let symbols = slice(obj.sym, obj.syms).iter().map(|sym| {
            Ok(Symbol {
                id: sym.id,
                global: sym.global != 0,
                section: sym.section,
                offset: small(sym.offset)?,
                frame: sym.frame,
            })
        });
        let relocations = slice(obj.rel, obj.rels).iter().map(|rel| {
            let section = u32::from(rel.section);
            if !matches!(section, TEXT | COLD) || !matches!(rel.kind, PC32 | PLT32) {
                return Err(Error::msg(format!(
                    "a relocation of kind {} in code",
                    rel.kind
                )));
            }
            Ok(Relocation {
                cold: section == COLD,
                offset: small(rel.offset)?,
                add: i32::try_from(rel.add).map_err(crate::compile::meta::bad)?,
                symbol: rel.sym,
            })
        });
        Ok(Object {
            text: section(TEXT).to_vec(),
            cold: section(COLD).to_vec(),
            rodata: section(RODATA).to_vec(),
            symbols: symbols.collect::<Result<_>>()?,
            relocations: relocations.collect::<Result<_>>()?,
            locs: slice(obj.loc, obj.locs).to_vec(),
            cold_locs: slice(obj.cold_loc, obj.cold_locs).to_vec(),
            sites: Vec::new(),
            places: 0,
        })
    }
}

/// # Safety
/// `first` is of `length` values, or `length` is 0.
unsafe fn slice<'a, T>(first: *const T, length: usize) -> &'a [T] {
    if length == 0 {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(first, length) }
}

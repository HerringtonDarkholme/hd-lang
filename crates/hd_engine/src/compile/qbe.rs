//! QBE as a library: some functions' text to machine code
//! (`vendor/qbe/qbe.h`).
#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_int};

use crate::{Error, Result};

#[repr(C)]
struct Sym {
    name: *const c_char,
    id: u32,
    section: u32,
    global: u32,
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

/// Code from an offset on, and the location in the Wasm that it is of.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Loc {
    pub offset: u32,
    pub wasm: u32,
}

const SECTIONS: usize = 5;
pub const UNDEFINED: u32 = 0;
pub const TEXT: u32 = 1;
pub const RODATA: u32 = 2;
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
}

unsafe extern "C" {
    fn qbe_compile(target: *const c_char, il: *const c_char, len: usize, obj: *mut Obj) -> c_int;
    fn qbe_error() -> *const c_char;
    fn qbe_done();
}

/// A symbol's name, or none for a constant, and its place.
pub struct Symbol {
    pub name: Option<Box<str>>,
    pub section: u32,
    pub offset: u32,
}

/// Four bytes of the text at `offset` that hold a symbol's address plus
/// `add`, relative to their own.
#[derive(Clone, Copy)]
pub struct Relocation {
    pub offset: u32,
    pub add: i32,
    pub symbol: u32,
}

/// The code of one call.
#[derive(Default)]
pub struct Object {
    pub text: Vec<u8>,
    pub rodata: Vec<u8>,
    pub symbols: Vec<Symbol>,
    pub relocations: Vec<Relocation>,
    pub locs: Vec<Loc>,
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

/// Compiles the functions of the text `il`.
pub fn compile(il: Vec<u8>) -> Result<Object> {
    let il = CString::new(il)?;
    DONE.with(|_| ());
    let mut obj = std::mem::MaybeUninit::<Obj>::uninit();
    // SAFETY: the text and its length are of one string with its final zero,
    // and QBE fills `obj` if it returns 0.
    let obj = unsafe {
        if qbe_compile(c"amd64_sysv".as_ptr(), il.as_ptr(), il.count_bytes(), obj.as_mut_ptr()) != 0 {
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
            let name = (!sym.name.is_null()).then(|| CStr::from_ptr(sym.name).to_string_lossy().into());
            Ok(Symbol { name, section: sym.section, offset: small(sym.offset)? })
        });
        let relocations = slice(obj.rel, obj.rels).iter().map(|rel| {
            if u32::from(rel.section) != TEXT || !matches!(rel.kind, PC32 | PLT32) {
                return Err(Error::msg(format!("a relocation of kind {} in code", rel.kind)));
            }
            Ok(Relocation {
                offset: small(rel.offset)?,
                add: i32::try_from(rel.add).map_err(crate::compile::meta::bad)?,
                symbol: rel.sym,
            })
        });
        Ok(Object {
            text: section(TEXT).to_vec(),
            rodata: section(RODATA).to_vec(),
            symbols: symbols.collect::<Result<_>>()?,
            relocations: relocations.collect::<Result<_>>()?,
            locs: slice(obj.loc, obj.locs).to_vec(),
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

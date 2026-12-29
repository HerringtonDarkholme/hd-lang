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
    #[cfg(test)]
    fn qbe_work_reset();
    #[cfg(test)]
    fn qbe_work_get(preheader_steps: *mut u64, const_hoist_steps: *mut u64);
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

/// A relocation in text or [`COLD`] at `offset` referencing `symbol` + `add`.
#[derive(Clone, Copy)]
pub struct Relocation {
    pub cold: bool,
    pub offset: u32,
    pub add: i64,
    pub symbol: u32,
    pub kind: u16,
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

/// Compiles the functions of `il` for the host target.
pub fn compile(il: &[u32]) -> Result<Object> {
    compile_for(crate::arch::QBE_TARGET, il)
}

/// Compiles the functions of `il` for `target`.
#[cfg(test)]
pub(super) fn compile_for(target: &CStr, il: &[u32]) -> Result<Object> {
    compile_for_impl(target, il)
}

#[cfg(not(test))]
fn compile_for(target: &CStr, il: &[u32]) -> Result<Object> {
    compile_for_impl(target, il)
}

#[cfg(test)]
pub(super) fn work_reset() {
    // SAFETY: resets thread-local work counters on the calling thread.
    unsafe { qbe_work_reset() }
}

#[cfg(test)]
pub(super) fn work_get() -> (u64, u64) {
    let mut preheader = 0u64;
    let mut const_hoist = 0u64;
    // SAFETY: reads thread-local work counters on the calling thread.
    unsafe { qbe_work_get(&raw mut preheader, &raw mut const_hoist) }
    (preheader, const_hoist)
}

fn compile_for_impl(target: &CStr, il: &[u32]) -> Result<Object> {
    DONE.with(|_| ());
    let mut obj = std::mem::MaybeUninit::<Obj>::uninit();
    // SAFETY: the words and their number are of one slice, and QBE fills `obj` if it returns 0.
    let obj = unsafe {
        if qbe_compile_words(target.as_ptr(), il.as_ptr(), il.len(), obj.as_mut_ptr()) != 0 {
            let why = CStr::from_ptr(qbe_error()).to_string_lossy();
            return Err(Error::msg(format!("QBE refused a function: {why}")));
        }
        obj.assume_init()
    };
    let is_arm64 = target.to_bytes().starts_with(b"arm64");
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
            let ok_kind = if target == crate::arch::QBE_TARGET {
                crate::arch::supported_relocation(rel.kind)
            } else if is_arm64 {
                matches!(rel.kind, 4 | 9 | 10 | 11)
            } else {
                matches!(rel.kind, 4 | 5)
            };
            if !matches!(section, TEXT | COLD) || !ok_kind {
                return Err(Error::msg(format!(
                    "a relocation of kind {} in code",
                    rel.kind
                )));
            }
            Ok(Relocation {
                cold: section == COLD,
                offset: small(rel.offset)?,
                add: rel.add,
                symbol: rel.sym,
                kind: rel.kind,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Compiles the full `qbe.files` compiler stage through QBE for every
    /// supported engine target (`amd64_sysv`, `amd64_win`, `arm64`,
    /// `arm64_apple`), exercising real Wasm-translated IL on all backends even
    /// when cross-target hosts are not present.
    #[test]
    fn all_qbe_targets_compile_stage_il() -> Result<()> {
        let mut parts = Vec::new();
        let mut rest: &[u8] = include_bytes!(env!("HD_QBE_FILES"));
        while let Some((length, after)) = rest.split_first_chunk() {
            let (part, after) = after.split_at(u32::from_le_bytes(*length) as usize);
            parts.push(part);
            rest = after;
        }
        let [_wasm, _places, function_parts @ ..] = &parts[..] else {
            return Err(Error::msg("qbe.files is truncated"));
        };
        let mut func_ils: Vec<Vec<u32>> = Vec::new();
        for bytes in function_parts {
            let words: Vec<u32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| u32::from_le_bytes(*word))
                .collect();
            let mut cursor = words.as_slice();
            while !cursor.is_empty() {
                let len = cursor[3] as usize + 2;
                let (il, after) = cursor.split_at(len);
                func_ils.push(il.to_vec());
                let syms = after[2] as usize;
                let sites = after[3] as usize;
                cursor = &after[4 + syms + sites * Site::WORDS..];
            }
        }
        assert!(!func_ils.is_empty(), "qbe.files had no functions");
        for target in [c"amd64_sysv", c"amd64_win", c"arm64", c"arm64_apple"] {
            let mut total_text = 0usize;
            for il in &func_ils {
                let obj = compile_for(target, il)?;
                total_text += obj.text.len();
            }
            assert!(
                total_text > 0,
                "target {} emitted no machine code",
                target.to_string_lossy()
            );
        }
        Ok(())
    }
}

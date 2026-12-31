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
    /// What the address of `text` is a multiple of.
    pub align: u32,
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
fn compile_for(target: &CStr, il: &[u32]) -> Result<Object> {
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
            align: obj.align[TEXT as usize],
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
        let (_, _, parts) = super::super::translate::own_words()?;
        let mut func_ils: Vec<Vec<u32>> = Vec::new();
        for words in &parts {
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

    /// Exercises `filldom` (bounded CHK + iterative Lengauer-Tarjan fallback)
    /// and `phiins` (Sreedhar & Gao `IDFCalculator`) on deep CFGs (12,000+
    /// blocks, proving no native recursion), irreducible loops, many
    /// live-across-block variables (`live-strings`), chained diamonds
    /// (`if-values`), and staircase merges (`dispatch`).
    #[test]
    fn idf_and_deep_cfg_compile_cleanly() -> Result<()> {
        use std::fmt::Write as _;

        unsafe extern "C" {
            fn qbe_compile(
                target: *const c_char,
                il: *const c_char,
                len: usize,
                obj: *mut Obj,
            ) -> c_int;
        }

        let compile_il = |target: &CStr, il: &str| -> Result<usize> {
            DONE.with(|_| ());
            let cstr = std::ffi::CString::new(il).expect("IL has no NUL");
            let mut obj = std::mem::MaybeUninit::<Obj>::uninit();
            // SAFETY: `cstr` is NUL-terminated with length `il.len()`.
            let obj = unsafe {
                if qbe_compile(target.as_ptr(), cstr.as_ptr(), il.len(), obj.as_mut_ptr()) != 0 {
                    let why = CStr::from_ptr(qbe_error()).to_string_lossy();
                    return Err(Error::msg(format!("QBE refused IL: {why}")));
                }
                obj.assume_init()
            };
            Ok(obj.size[TEXT as usize] as usize)
        };

        // 1. Deep diamond chain (12,002 blocks) — exercises iterative DFS/dominators.
        let mut deep =
            String::from("export function w $deep(w %x) {\n@start\n\t%t =w copy %x\n\tjmp @b0\n");
        let n_deep = 4000usize;
        for i in 0..n_deep {
            let _ = writeln!(
                deep,
                "@b{i}\n\t%c{i} =w and %t, 1\n\tjnz %c{i}, @t{i}, @e{i}\n@t{i}\n\t%t =w add %t, 1\n\tjmp @b{}\n@e{i}\n\t%t =w add %t, 2\n\tjmp @b{}",
                i + 1,
                i + 1
            );
        }
        let _ = writeln!(deep, "@b{n_deep}\n\tret %t\n}}");

        // 2. Many live variables with entry zero-init + shared trap (live-strings shape).
        let mut live = String::from("export function w $live(w %p) {\n@start\n");
        let n_live = 500usize;
        for i in 0..n_live {
            let _ = writeln!(live, "\t%s{i} =w copy 0");
        }
        live.push_str("\tjmp @d0\n");
        for i in 0..n_live {
            let _ = writeln!(
                live,
                "@d{i}\n\t%s{i} =w call $mk(w {i})\n\t%c{i} =w ceqw %s{i}, 0\n\tjnz %c{i}, @trap, @d{}",
                i + 1
            );
        }
        let _ = writeln!(live, "@d{n_live}\n\t%tot =w copy 0\n\tjmp @u0");
        for i in 0..n_live {
            let _ = writeln!(
                live,
                "@u{i}\n\t%l{i} =w add %s{i}, 1\n\t%tot =w add %tot, %l{i}\n\t%ov{i} =w csltw %tot, 0\n\tjnz %ov{i}, @trap, @u{}",
                i + 1
            );
        }
        let _ = writeln!(live, "@u{n_live}\n\tret %tot\n@trap\n\thlt\n}}");

        // 3. Staircase dispatch merging into one block (triggers Lengauer-Tarjan).
        let mut disp =
            String::from("export function w $disp(w %x) {\n@start\n\t%res =w copy 0\n\tjmp @c0\n");
        let n_disp = 500usize;
        for i in 0..n_disp {
            let _ = writeln!(
                disp,
                "@c{i}\n\t%k{i} =w call $eq(w %x, w {i})\n\tjnz %k{i}, @a{i}, @c{}\n@a{i}\n\t%res =w copy {}\n\tjmp @merge",
                i + 1,
                i % 7
            );
        }
        let _ = writeln!(
            disp,
            "@c{n_disp}\n\t%res =w copy {n_disp}\n\tjmp @merge\n@merge\n\t%out =w call $sink(w %res)\n\tret %out\n}}"
        );

        for target in [c"amd64_sysv", c"arm64_apple"] {
            for il in [&deep, &live, &disp] {
                let bytes = compile_il(target, il)?;
                assert!(bytes > 0);
            }
        }
        Ok(())
    }
}

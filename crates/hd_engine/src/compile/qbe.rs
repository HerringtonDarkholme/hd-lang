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
    fn qbe_code(il: *const u32, count: usize, out: *mut [u64; 2]) -> c_int;
}

/// The address of QBE's function `name`, for hd's own program.
pub(crate) fn function(name: &str) -> Option<usize> {
    match name {
        "qbe_code" => Some(qbe_code as *const () as usize),
        "qbe_done" => Some(qbe_done as *const () as usize),
        _ => None,
    }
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
    use std::fmt::Write as _;

    use super::*;

    /// Compiles the full `image.files` compiler stage through QBE for every
    /// supported engine target (`amd64_sysv`, `amd64_win`, `arm64`,
    /// `arm64_apple`), exercising real Wasm-translated IL on all backends even
    /// when cross-target hosts are not present.
    #[test]
    fn all_qbe_targets_compile_stage_il() -> Result<()> {
        let (_, _, parts) = super::super::own_words()?;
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
        assert!(!func_ils.is_empty(), "image.files had no functions");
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

    unsafe extern "C" {
        fn qbe_compile(
            target: *const c_char,
            il: *const c_char,
            len: usize,
            obj: *mut Obj,
        ) -> c_int;
        #[cfg(feature = "testing")]
        fn qbe_ssa_work(out: *mut u64);
        #[cfg(feature = "testing")]
        fn qbe_alloc_work() -> u64;
    }

    /// The size of the machine code of `il`, the work on dominators and on
    /// phis, and the bytes that the passes took. Without `testing` nothing
    /// counts the last three.
    fn compile_text(target: &CStr, il: &str) -> Result<(usize, [u64; 2], u64)> {
        DONE.with(|_| ());
        let cstr = std::ffi::CString::new(il).expect("IL has no NUL");
        let mut obj = std::mem::MaybeUninit::<Obj>::uninit();
        #[cfg(feature = "testing")]
        let (mut work, bytes);
        #[cfg(not(feature = "testing"))]
        let (work, bytes) = ([0u64; 2], 0);
        // SAFETY: `cstr` is NUL-terminated with length `il.len()`, QBE fills
        // `obj` if it returns 0, and under `testing` the last two read and
        // reset this thread's counters.
        let obj = unsafe {
            #[cfg(feature = "testing")]
            {
                work = [0u64; 2];
                qbe_ssa_work(work.as_mut_ptr());
                qbe_alloc_work();
            }
            if qbe_compile(target.as_ptr(), cstr.as_ptr(), il.len(), obj.as_mut_ptr()) != 0 {
                let why = CStr::from_ptr(qbe_error()).to_string_lossy();
                return Err(Error::msg(format!("QBE refused IL: {why}")));
            }
            #[cfg(feature = "testing")]
            {
                qbe_ssa_work(work.as_mut_ptr());
                bytes = qbe_alloc_work();
            }
            obj.assume_init()
        };
        Ok((obj.size[TEXT as usize] as usize, work, bytes))
    }

    /// Exercises `filldom` (bounded CHK + iterative Lengauer-Tarjan fallback)
    /// and `phiins` (Sreedhar & Gao `IDFCalculator`) on:
    /// 1. A 12,002-block deep diamond chain (proves iterative traversal with
    ///    zero native recursion).
    /// 2. Deterministic work-count linearity (`work(4n) <= 5.5 * work(n)`
    ///    under `--features testing` via `QBE_COUNT_WORK` / `qbe_ssa_work`,
    ///    whereas quadratic `inter` / `fillfron` / per-variable backward
    ///    liveness walks grow ~16x) across all four Cause B shapes:
    ///    - `live-strings`, `if-values`, and `dispatch` (end-to-end native
    ///      scale is also gated by Lane 4's `live-strings`, `if-values`, and
    ///      `dispatch-on-strings` rows in `tools/src/metrics_scale_builds.hd`),
    ///    - `multidef-long` (`n` variables defined in both arms of a branch
    ///      and live across `n` downstream blocks before use — exercises
    ///      Tier 2 budgeted `IDFCalculator` and has no dedicated Lane 4 row).
    #[test]
    fn idf_and_deep_cfg_compile_cleanly() -> Result<()> {
        let gen_live = |n: usize| {
            let mut il = String::from("export function w $live(w %p) {\n@start\n");
            for i in 0..n {
                let _ = writeln!(il, "\t%s{i} =w copy 0");
            }
            il.push_str("\tjmp @d0\n");
            for i in 0..n {
                let _ = writeln!(
                    il,
                    "@d{i}\n\t%s{i} =w call $mk(w {i})\n\t%c{i} =w ceqw %s{i}, 0\n\tjnz %c{i}, @trap, @d{}",
                    i + 1
                );
            }
            let _ = writeln!(il, "@d{n}\n\t%tot =w copy 0\n\tjmp @u0");
            for i in 0..n {
                let _ = writeln!(
                    il,
                    "@u{i}\n\t%l{i} =w add %s{i}, 1\n\t%tot =w add %tot, %l{i}\n\t%ov{i} =w csltw %tot, 0\n\tjnz %ov{i}, @trap, @u{}",
                    i + 1
                );
            }
            let _ = writeln!(il, "@u{n}\n\tret %tot\n@trap\n\thlt\n}}");
            il
        };

        let gen_if_values = |n: usize| {
            let mut il =
                String::from("export function w $ifv(w %p) {\n@start\n\t%t =w copy 1\n\tjmp @h0\n");
            for i in 0..n {
                let _ = writeln!(
                    il,
                    "@h{i}\n\t%c{i} =w csgtw %t, 0\n\tjnz %c{i}, @t{i}, @e{i}\n@t{i}\n\t%v{i} =w add %t, 1\n\t%ov{i} =w ceqw %v{i}, 0\n\tjnz %ov{i}, @trap, @t{i}_ok\n@t{i}_ok\n\t%r{i} =w copy %v{i}\n\tjmp @j{i}\n@e{i}\n\t%r{i} =w copy 0\n\tjmp @j{i}\n@j{i}\n\t%t =w copy %r{i}\n\tjmp @h{}",
                    i + 1
                );
            }
            let _ = writeln!(il, "@h{n}\n\tret %t\n@trap\n\thlt\n}}");
            il
        };

        let gen_dispatch = |n: usize| {
            let mut il = String::from(
                "export function w $disp(w %x) {\n@start\n\t%res =w copy 0\n\tjmp @c0\n",
            );
            for i in 0..n {
                let _ = writeln!(
                    il,
                    "@c{i}\n\t%k{i} =w call $eq(w %x, w {i})\n\tjnz %k{i}, @a{i}, @c{}\n@a{i}\n\t%res =w copy {}\n\tjmp @merge",
                    i + 1,
                    i % 7
                );
            }
            let _ = writeln!(
                il,
                "@c{n}\n\t%res =w copy {n}\n\tjmp @merge\n@merge\n\t%out =w call $sink(w %res)\n\tret %out\n}}"
            );
            il
        };

        let gen_multidef_long = |n: usize| {
            let mut il = String::from("export function w $md(w %c) {\n@start\n");
            for i in 0..n {
                let _ = writeln!(il, "\t%v{i} =w copy 0");
            }
            il.push_str("\tjnz %c, @ta, @tb\n@ta\n");
            for i in 0..n {
                let _ = writeln!(il, "\t%v{i} =w add %c, {i}");
            }
            il.push_str("\tjmp @m0\n@tb\n");
            for i in 0..n {
                let _ = writeln!(il, "\t%v{i} =w sub %c, {i}");
            }
            il.push_str("\tjmp @m0\n");
            for i in 0..n {
                let _ = writeln!(
                    il,
                    "@m{i}\n\t%z{i} =w call $side(w {i})\n\tjnz %z{i}, @trap, @m{}",
                    i + 1
                );
            }
            let _ = writeln!(il, "@m{n}\n\t%s =w copy 0");
            for i in 0..n {
                let _ = writeln!(il, "\t%s =w add %s, %v{i}");
            }
            il.push_str("\tret %s\n@trap\n\thlt\n}\n");
            il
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

        for target in [c"amd64_sysv", c"arm64_apple"] {
            let (bytes, ..) = compile_text(target, &deep)?;
            assert!(bytes > 0);
        }

        // 2. Work-count linearity gate on all four Cause B shapes at n=250 vs 4n=1000.
        let shapes: [(&str, &dyn Fn(usize) -> String); 4] = [
            ("live-strings", &gen_live),
            ("if-values", &gen_if_values),
            ("dispatch", &gen_dispatch),
            ("multidef-long", &gen_multidef_long),
        ];
        for (name, make) in shapes {
            let small_il = make(250);
            let large_il = make(1000);
            let (small_bytes, small_work, _) = compile_text(c"arm64_apple", &small_il)?;
            let (large_bytes, large_work, _) = compile_text(c"arm64_apple", &large_il)?;
            assert!(small_bytes > 0 && large_bytes > 0);
            #[cfg(feature = "testing")]
            {
                let [small_dom, small_phi] = small_work;
                let [large_dom, large_phi] = large_work;
                assert!(
                    small_dom > 0 && small_phi > 0,
                    "{name}: expected non-zero work counts, got dom={small_dom} phi={small_phi}"
                );
                assert!(
                    large_dom * 2 <= small_dom * 11,
                    "{name}: filldom work is superlinear ({small_dom} -> {large_dom})"
                );
                assert!(
                    large_phi * 2 <= small_phi * 11,
                    "{name}: phiins work is superlinear ({small_phi} -> {large_phi})"
                );
            }
            #[cfg(not(feature = "testing"))]
            let _ = (name, small_work, large_work);
        }
        Ok(())
    }

    /// A function of four times the code takes four times the memory: what is
    /// live at each block is a set that shares its nodes with the next one's
    /// (`vendor/qbe/pset.c`). As a bitset for each block it took sixteen times
    /// as much, and 24,576 lines in one function ran out of memory. Checks one
    /// after the other have many values and few that live at once. Values that
    /// live across calls have many at once, and as many stack slots. A loop
    /// around them makes each block's set grow twice.
    ///
    /// cost: 6 compiles for each of 2 targets, the largest of 12,000 blocks.
    #[test]
    fn memory_follows_the_code_of_a_function() -> Result<()> {
        let make = |n: usize, held: bool, looped: bool| {
            let mut il = String::from("export function w $f(w %n) {\n@start\n\tjmp @top\n@top\n");
            il.push_str("\t%i =w phi @start 0, @end %next\n");
            il.push_str("\t%t0 =w add %n, %i\n\tjmp @b0\n");
            for k in 0..n {
                let from = if held {
                    String::from("%n")
                } else {
                    format!("%t{k}")
                };
                let _ = writeln!(
                    il,
                    "@b{k}\n\t%v{k} =w call $g(w {from}, w {k})\n\t%c{k} =w csltw %v{k}, 0\n\tjnz %c{k}, @trap, @o{k}\n@o{k}\n\t%t{} =w xor %v{k}, %i\n\tjmp @b{}",
                    k + 1,
                    k + 1
                );
            }
            let _ = writeln!(il, "@b{n}\n\t%s0 =w copy %t{n}");
            if held {
                for k in 0..n {
                    let _ = writeln!(il, "\t%s{} =w call $g(w %s{k}, w %v{k})", k + 1);
                }
            } else {
                let _ = writeln!(il, "\t%s{n} =w copy %s0");
            }
            let again = if looped {
                format!("%s{n}")
            } else {
                String::from("0")
            };
            let _ = writeln!(
                il,
                "\tjmp @end\n@end\n\t%next =w add %i, 1\n\tjnz {again}, @top, @out\n@out\n\tret %s{n}\n@trap\n\thlt\n}}"
            );
            il
        };
        for target in [c"amd64_sysv", c"arm64_apple"] {
            for (held, looped) in [(false, false), (true, false), (true, true)] {
                let (text, _, small) = compile_text(target, &make(1500, held, looped))?;
                let (more, _, large) = compile_text(target, &make(6000, held, looped))?;
                assert!(text > 0 && more > 3 * text);
                #[cfg(feature = "testing")]
                assert!(
                    small > 0 && large < 5 * small,
                    "{target:?}, held {held}, looped {looped}: {small} bytes became {large}"
                );
                #[cfg(not(feature = "testing"))]
                let _ = (small, large);
            }
        }
        Ok(())
    }
}

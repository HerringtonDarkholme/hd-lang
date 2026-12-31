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

    unsafe extern "C" {
        fn qbe_compile_seeded(
            target: *const c_char,
            il: *const c_char,
            len: usize,
            seed: u32,
            obj: *mut Obj,
        ) -> c_int;
    }

    struct LinkedObj {
        map: crate::os::Map,
        exports: std::collections::BTreeMap<String, usize>,
    }

    impl LinkedObj {
        fn sym_ptr(&self, name: &str) -> *const u8 {
            let off = self.exports[name];
            // SAFETY: `off` is within `self.map`.
            unsafe { self.map.first().add(off) }
        }
    }

    fn emit_veneer(buf: &mut Vec<u8>, target: usize) {
        #[cfg(target_arch = "aarch64")]
        {
            buf.extend_from_slice(&0x5800_0050_u32.to_le_bytes()); // ldr x16, #8
            buf.extend_from_slice(&0xd61f_0200_u32.to_le_bytes()); // br x16
            buf.extend_from_slice(&(target as u64).to_le_bytes());
        }
        #[cfg(target_arch = "x86_64")]
        {
            buf.extend_from_slice(&[0xff, 0x25, 0x00, 0x00, 0x00, 0x00]); // jmp [rip+0]
            buf.extend_from_slice(&(target as u64).to_le_bytes());
            buf.extend_from_slice(&[0xcc, 0xcc]);
        }
    }

    fn compile_and_link_seeded(
        il: &str,
        seed: u32,
        externals: &[(&str, usize)],
    ) -> Result<LinkedObj> {
        const DATA: u32 = 3;
        DONE.with(|_| ());
        let mut c_il = il.as_bytes().to_vec();
        c_il.push(0);
        let mut raw = std::mem::MaybeUninit::<Obj>::uninit();
        let obj = unsafe {
            if qbe_compile_seeded(
                crate::arch::QBE_TARGET.as_ptr(),
                c_il.as_ptr().cast(),
                il.len(),
                seed,
                raw.as_mut_ptr(),
            ) != 0
            {
                let why = CStr::from_ptr(qbe_error()).to_string_lossy();
                return Err(Error::msg(format!("qbe_compile_seeded failed: {why}")));
            }
            raw.assume_init()
        };

        let align16 = |x: usize| (x + 15) & !15;
        let (image, exports) = unsafe {
            let sec = |k: u32| slice(obj.section[k as usize], obj.size[k as usize] as usize);
            let text = sec(TEXT);
            let cold = sec(COLD);
            let rodata = sec(RODATA);
            let data = sec(DATA);
            let syms = slice(obj.sym, obj.syms);
            let rels = slice(obj.rel, obj.rels);

            let off_text = 0usize;
            let off_cold = align16(off_text + text.len());
            let off_veneer = align16(off_cold + cold.len());
            let nveneers = syms.iter().filter(|s| s.section == UNDEFINED).count();
            let off_rodata = align16(off_veneer + nveneers * 16);
            let off_data = align16(off_rodata + rodata.len());
            let total = align16(off_data + data.len()).max(16);

            let mut image = vec![0u8; total];
            image[off_text..off_text + text.len()].copy_from_slice(text);
            image[off_cold..off_cold + cold.len()].copy_from_slice(cold);
            image[off_rodata..off_rodata + rodata.len()].copy_from_slice(rodata);
            image[off_data..off_data + data.len()].copy_from_slice(data);

            let mut sym_off = vec![0usize; syms.len()];
            let mut exports = std::collections::BTreeMap::new();
            let mut vcur = off_veneer;
            for (idx, s) in syms.iter().enumerate() {
                let name = if s.name.is_null() {
                    None
                } else {
                    Some(CStr::from_ptr(s.name).to_string_lossy().into_owned())
                };
                let off = match s.section {
                    TEXT => off_text + usize::try_from(s.offset).unwrap(),
                    COLD => off_cold + usize::try_from(s.offset).unwrap(),
                    RODATA => off_rodata + usize::try_from(s.offset).unwrap(),
                    DATA => off_data + usize::try_from(s.offset).unwrap(),
                    UNDEFINED => {
                        let nm = name.as_deref().unwrap_or("");
                        let &(_, target) = externals
                            .iter()
                            .find(|(k, _)| *k == nm)
                            .ok_or_else(|| Error::msg(format!("unresolved symbol {nm}")))?;
                        let mut vbuf = Vec::with_capacity(16);
                        emit_veneer(&mut vbuf, target);
                        image[vcur..vcur + vbuf.len()].copy_from_slice(&vbuf);
                        let placed = vcur;
                        vcur += 16;
                        placed
                    }
                    other => return Err(Error::msg(format!("unexpected section {other}"))),
                };
                sym_off[idx] = off;
                if s.section == TEXT
                    && let Some(nm) = name
                {
                    exports.insert(nm, off);
                }
            }

            for r in rels {
                let base = match u32::from(r.section) {
                    TEXT => off_text,
                    COLD => off_cold,
                    other => return Err(Error::msg(format!("reloc in section {other}"))),
                };
                let at = base + usize::try_from(r.offset).unwrap();
                let to = sym_off[r.sym as usize];
                crate::arch::apply_relocation(&mut image, at, to, r.add, r.kind)?;
            }
            (image, exports)
        };

        let map = crate::os::Map::from_bytes(&image)?;
        map.make_executable(0, image.len())?;
        Ok(LinkedObj { map, exports })
    }

    extern "C" fn test_clob(b: i64, d: f64, s: f32, i: i32) -> i64 {
        #[expect(clippy::cast_possible_truncation)]
        let r = b
            .wrapping_add((d as i64).wrapping_mul(3))
            .wrapping_add(s as i64)
            .wrapping_add(i64::from(i));
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!(
                "mov x1, #-1", "mov x2, x1", "mov x3, x1", "mov x4, x1",
                "mov x5, x1", "mov x6, x1", "mov x7, x1", "mov x8, x1",
                "mov x9, x1", "mov x10, x1", "mov x11, x1", "mov x12, x1",
                "mov x13, x1", "mov x14, x1", "mov x15, x1", "mov x16, x1",
                "movi v0.2d, #0", "movi v1.2d, #0", "movi v2.2d, #0",
                "movi v16.2d, #0", "movi v17.2d, #0", "movi v30.2d, #0",
                out("x1") _, out("x2") _, out("x3") _, out("x4") _,
                out("x5") _, out("x6") _, out("x7") _, out("x8") _,
                out("x9") _, out("x10") _, out("x11") _, out("x12") _,
                out("x13") _, out("x14") _, out("x15") _, out("x16") _,
                out("v0") _, out("v1") _, out("v2") _,
                out("v16") _, out("v17") _, out("v30") _,
                options(nostack),
            );
        }
        r
    }

    extern "C" fn test_nine(
        a: i64,
        b: i64,
        v: i64,
        p: i64,
        e: i64,
        f: i64,
        g: i64,
        h: i64,
        i: i64,
    ) -> i64 {
        let r = a + 2 * b + v + i64::from(p != 0) + e * f * g * h + i;
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!(
                "mov x1, #-1", "mov x2, x1", "mov x3, x1", "mov x4, x1",
                "mov x5, x1", "mov x6, x1", "mov x7, x1", "mov x8, x1",
                "mov x9, x1", "mov x10, x1", "mov x11, x1", "mov x12, x1",
                "mov x13, x1", "mov x14, x1", "mov x15, x1", "mov x16, x1",
                out("x1") _, out("x2") _, out("x3") _, out("x4") _,
                out("x5") _, out("x6") _, out("x7") _, out("x8") _,
                out("x9") _, out("x10") _, out("x11") _, out("x12") _,
                out("x13") _, out("x14") _, out("x15") _, out("x16") _,
                options(nostack),
            );
        }
        r
    }

    extern "C" fn test_note(n: i32) -> i32 {
        n * 1000
    }

    extern "C" fn test_stop(_n: i32) {
        panic!("unexpected cold.ssa stop()");
    }

    extern "C" fn test_clob_one(x: i64) -> i64 {
        let r = x.wrapping_mul(3).wrapping_add(7);
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!(
                "mov x1, #-1", "mov x2, x1", "mov x3, x1", "mov x4, x1",
                "mov x5, x1", "mov x6, x1", "mov x7, x1", "mov x8, x1",
                "mov x9, x1", "mov x10, x1", "mov x11, x1", "mov x12, x1",
                "mov x13, x1", "mov x14, x1", "mov x15, x1", "mov x16, x1",
                out("x1") _, out("x2") _, out("x3") _, out("x4") _,
                out("x5") _, out("x6") _, out("x7") _, out("x8") _,
                out("x9") _, out("x10") _, out("x11") _, out("x12") _,
                out("x13") _, out("x14") _, out("x15") _, out("x16") _,
                options(nostack),
            );
        }
        r
    }

    #[test]
    fn keepcall_and_cold_object_code_run_with_weights() -> Result<()> {
        #[repr(C)]
        struct MixData {
            d: f64,
            s: f32,
            z: f32,
        }

        let qbe_tests =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/qbe/test");
        if qbe_tests.is_dir() {
            let keepcall_il = std::fs::read_to_string(qbe_tests.join("keepcall.ssa"))?;
            let cold_il = std::fs::read_to_string(qbe_tests.join("cold.ssa"))?;

            let mix_ref = |m: &MixData, n: i32| -> i64 {
                let p = std::ptr::from_ref(m).cast::<u64>();
                let (l1, l2) = unsafe { (*p, *p.add(1)) };
                let (mut d, mut s, mut x) = (m.d, m.s, 1u64);
                for i in 0..n {
                    let a = x.wrapping_mul(l1);
                    let mut y = a ^ l2;
                    if i.trailing_zeros() >= 2 {
                        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let add = (d as i64)
                            .wrapping_mul(3)
                            .wrapping_add(s as i64)
                            .wrapping_add(i64::from(i)) as u64;
                        y = y.wrapping_add(add);
                    }
                    x = y.wrapping_add(a);
                    d *= 1.5;
                    s += 0.5;
                }
                #[expect(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                (x as i64 ^ (d as i64)).wrapping_add(s as i64)
            };

            for seed in 1..=8u32 {
                let kc = compile_and_link_seeded(
                    &keepcall_il,
                    seed,
                    &[("clob", test_clob as *const () as usize)],
                )?;
                let mix: extern "C" fn(*const MixData, i32) -> i64 =
                    unsafe { std::mem::transmute(kc.sym_ptr("mix")) };
                let fast: extern "C" fn(*mut i64, *const (), i64, i64) -> i64 =
                    unsafe { std::mem::transmute(kc.sym_ptr("fast")) };
                let m = MixData {
                    d: 3.25,
                    s: 7.5,
                    z: 1.0,
                };
                for n in 0..40 {
                    assert_eq!(
                        mix(&raw const m, n),
                        mix_ref(&m, n),
                        "keepcall mix seed={seed} n={n}"
                    );
                }
                let mut v = [7i64, 1000];
                let nine_ptr = test_nine as *const ();
                assert_eq!(fast(&raw mut v[0], nine_ptr, 3, 4), (7 + 3) * 4);
                assert_eq!(v[0], 7);
                let expected_r = 3 + 8 + 1000 + 1 + 5 * 6 * 7 * 8 + 4;
                assert_eq!(fast(&raw mut v[1], nine_ptr, 3, 4), (expected_r + 3) * 4);
                assert_eq!(v[1], expected_r);

                let cold = compile_and_link_seeded(
                    &cold_il,
                    seed,
                    &[
                        ("stop", test_stop as *const () as usize),
                        ("note", test_note as *const () as usize),
                    ],
                )?;
                let sel: extern "C" fn(u32, i32) -> i32 =
                    unsafe { std::mem::transmute(cold.sym_ptr("sel")) };
                let loop_fn: extern "C" fn(*const i32, i32) -> i64 =
                    unsafe { std::mem::transmute(cold.sym_ptr("loop")) };
                assert_eq!(sel(0, 4), 14, "cold sel(0,4) seed={seed}");
                assert_eq!(sel(2, 4), 12, "cold sel(2,4) seed={seed}");
                assert_eq!(sel(4, 4), 28, "cold sel(4,4) seed={seed}");
                assert_eq!(sel(5, 4), -4, "cold sel(5,4) seed={seed}");
                assert_eq!(sel(u32::MAX, -6), -6, "cold sel(-1,-6) seed={seed}");
                let a = [8i32, 1, 3, 5, 2];
                assert_eq!(loop_fn(a.as_ptr(), 4), 1111, "cold loop(a,4) seed={seed}");
                assert_eq!(loop_fn(a.as_ptr(), 0), 0, "cold loop(a,0) seed={seed}");
            }
        }

        // Targeted FrKeep edge cases:
        // 1. FrKeep ending in a conditional branch (`csltl` + `jnz`) verifying NZCV flag preservation
        // 2. FrKeep ending in `ret` verifying no double-pop of x29/x30/sp
        // 3. FrKeep ending in `jtbl` verifying jump-table dispatch after frame teardown
        // 4. Large-frame (> 4095 B) FrKeep block ending in a conditional branch
        let edge_il = r"
export function l $keep_flags(l %x, l %y, l %lim) {
@start
	%c0 =w csltl %x, 100
	jnz %c0, @fast, @rare
@rare
	%r =l call $clob1(l %x)
	%lt =w csltl %r, %lim
	jnz %lt, @lo, @hi
@lo
	%a =l add %r, %y
	ret %a
@hi
	%b =l sub %r, %y
	ret %b
@fast
	%f =l add %x, %y
	ret %f
}

export function l $keep_ret(l %x, l %y) {
@start
	%c0 =w csltl %x, 100
	jnz %c0, @fast, @rare
@rare
	%r =l call $clob1(l %x)
	%s =l add %r, %y
	ret %s
@fast
	%f =l sub %x, %y
	ret %f
}

export function l $keep_jtbl(l %x, l %y) {
@start
	%c0 =w csltl %x, 100
	jnz %c0, @fast, @rare
@rare
	%r =l call $clob1(l %x)
	%idx =w and %r, 3
	jtbl %idx, @def, @c0, @c1, @c2
@c0
	%r0 =l add %y, 10
	ret %r0
@c1
	%r1 =l add %y, 20
	ret %r1
@c2
	%r2 =l add %y, 30
	ret %r2
@def
	%r3 =l add %y, 40
	ret %r3
@fast
	ret %y
}

export function l $keep_bigframe(l %x, l %y, l %lim) {
@start
	%buf =l alloc8 4200
	%c0 =w csltl %x, 100
	jnz %c0, @fast, @check
@check
	%c1 =w ceql %x, 999
	jnz %c1, @usebuf, @rare
@usebuf
	storel %y, %buf
	%v =l loadl %buf
	ret %v
@rare
	%r =l call $clob1(l %x)
	%lt =w csltl %r, %lim
	jnz %lt, @lo, @hi
@lo
	%a =l add %r, %y
	ret %a
@hi
	%b =l sub %r, %y
	ret %b
@fast
	%f =l add %x, %y
	ret %f
}
";
        for seed in 1..=8u32 {
            let linked = compile_and_link_seeded(
                edge_il,
                seed,
                &[("clob1", test_clob_one as *const () as usize)],
            )?;
            let keep_flags: extern "C" fn(i64, i64, i64) -> i64 =
                unsafe { std::mem::transmute(linked.sym_ptr("keep_flags")) };
            let keep_ret: extern "C" fn(i64, i64) -> i64 =
                unsafe { std::mem::transmute(linked.sym_ptr("keep_ret")) };
            let keep_jtbl: extern "C" fn(i64, i64) -> i64 =
                unsafe { std::mem::transmute(linked.sym_ptr("keep_jtbl")) };
            let keep_big: extern "C" fn(i64, i64, i64) -> i64 =
                unsafe { std::mem::transmute(linked.sym_ptr("keep_bigframe")) };

            assert_eq!(keep_flags(5, 11, 500), 16, "keep_flags fast seed={seed}");
            // clob1(200) = 607
            assert_eq!(keep_flags(200, 11, 700), 618, "keep_flags lo seed={seed}");
            assert_eq!(keep_flags(200, 11, 500), 596, "keep_flags hi seed={seed}");

            assert_eq!(keep_ret(5, 11), -6, "keep_ret fast seed={seed}");
            assert_eq!(keep_ret(200, 11), 618, "keep_ret rare seed={seed}");

            assert_eq!(keep_jtbl(5, 100), 100, "keep_jtbl fast seed={seed}");
            // clob1(101)=310 (&3=2 -> +30), clob1(102)=313 (&3=1 -> +20),
            // clob1(103)=316 (&3=0 -> +10), clob1(100)=307 (&3=3 -> +40)
            assert_eq!(keep_jtbl(103, 100), 110, "keep_jtbl c0 seed={seed}");
            assert_eq!(keep_jtbl(102, 100), 120, "keep_jtbl c1 seed={seed}");
            assert_eq!(keep_jtbl(101, 100), 130, "keep_jtbl c2 seed={seed}");
            assert_eq!(keep_jtbl(100, 100), 140, "keep_jtbl def seed={seed}");

            assert_eq!(keep_big(5, 11, 500), 16, "keep_big fast seed={seed}");
            assert_eq!(keep_big(999, 42, 500), 42, "keep_big usebuf seed={seed}");
            assert_eq!(keep_big(200, 11, 700), 618, "keep_big lo seed={seed}");
            assert_eq!(keep_big(200, 11, 500), 596, "keep_big hi seed={seed}");
        }
        Ok(())
    }
}

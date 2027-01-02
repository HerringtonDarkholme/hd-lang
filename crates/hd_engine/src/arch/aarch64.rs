//! ARM64 implementation of CPU primitives (AAPCS64, macOS and Linux).
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::CStr;

use crate::code::{Module, Return, module_at};
use crate::compile::meta::bad;
use crate::switch::{Activation, Fault};
use crate::trace::{At, Stack};
use crate::{Error, Result, Trap};

/// The QBE target name for this CPU and OS.
#[cfg(target_os = "macos")]
pub const QBE_TARGET: &CStr = c"arm64_apple";
#[cfg(not(target_os = "macos"))]
pub const QBE_TARGET: &CStr = c"arm64";

/// Padding byte between compiled functions (`0x0000_0000` is `udf #0`).
pub const CODE_PAD: u8 = 0x00;

/// Relocations emitted in ARM64 code (`vendor/qbe/qbe.h`).
const PC32: u16 = 4;
const AARCH64_CALL26: u16 = 9;
const AARCH64_ADRP21: u16 = 10;
const AARCH64_ADD12: u16 = 11;

/// Baseline ARMv8-A includes NEON and LL/SC atomics on every ARM64 CPU.
#[expect(clippy::unnecessary_wraps, reason = "matches x86_64::check_cpu")]
pub fn check_cpu() -> Result<()> {
    Ok(())
}

/// Invalidates the instruction cache after writing machine code.
///
/// # Safety
/// `[start, start + len)` is mapped readable memory.
pub unsafe fn flush_icache(start: *const u8, len: usize) {
    if len == 0 {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn sys_icache_invalidate(start: *const std::ffi::c_void, len: usize);
        }
        // SAFETY: caller guarantees the range is mapped.
        unsafe { sys_icache_invalidate(start.cast(), len) };
    }
    #[cfg(not(target_os = "macos"))]
    {
        unsafe extern "C" {
            // Of the C compiler's runtime, which Rust links.
            fn __clear_cache(start: *const std::ffi::c_void, end: *const std::ffi::c_void);
        }
        // SAFETY: caller guarantees the range is mapped.
        unsafe { __clear_cache(start.cast(), start.add(len).cast()) };
    }
}

pub fn supported_relocation(kind: u16) -> bool {
    matches!(kind, PC32 | AARCH64_CALL26 | AARCH64_ADRP21 | AARCH64_ADD12)
}

pub fn apply_relocation(image: &mut [u8], at: usize, to: i64, add: i64, kind: u16) -> Result<()> {
    debug_assert!(supported_relocation(kind));
    let at_i = i64::try_from(at).map_err(bad)?;
    match kind {
        PC32 => {
            let value = i32::try_from(to + add - at_i).map_err(bad)?;
            image[at..][..4].copy_from_slice(&value.to_le_bytes());
        }
        AARCH64_CALL26 => {
            let delta = to + add - at_i;
            if delta & 3 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) {
                return Err(Error::msg("arm64 branch target out of 128 MiB range"));
            }
            let mut insn = u32::from_le_bytes(image[at..][..4].try_into().map_err(bad)?);
            let imm26 = ((delta >> 2).cast_unsigned() as u32) & 0x03FF_FFFF;
            insn = (insn & 0xFC00_0000) | imm26;
            image[at..][..4].copy_from_slice(&insn.to_le_bytes());
        }
        AARCH64_ADRP21 => {
            let target = (to + add).cast_unsigned();
            let pc_page = (at as u64) & !0xFFF;
            let target_page = target & !0xFFF;
            let pages = (target_page.cast_signed() - pc_page.cast_signed()) >> 12;
            if !(-(1 << 20)..(1 << 20)).contains(&pages) {
                return Err(Error::msg("arm64 adrp target out of 4 GiB range"));
            }
            let mut insn = u32::from_le_bytes(image[at..][..4].try_into().map_err(bad)?);
            let pages_u = pages.cast_unsigned();
            let immlo = ((pages_u & 3) as u32) << 29;
            let immhi = (((pages_u >> 2) & 0x7FFFF) as u32) << 5;
            insn = (insn & 0x9F00_001F) | immlo | immhi;
            image[at..][..4].copy_from_slice(&insn.to_le_bytes());
        }
        AARCH64_ADD12 => {
            let target = (to + add).cast_unsigned();
            let mut insn = u32::from_le_bytes(image[at..][..4].try_into().map_err(bad)?);
            // A load or a store counts in units of its size.
            let scale = if insn & 0x3B00_0000 != 0x3900_0000 {
                0
            } else if insn & 0x0480_0000 == 0x0480_0000 {
                4
            } else {
                insn >> 30
            };
            let low = (target & 0xFFF) as u32;
            if low & ((1 << scale) - 1) != 0 {
                return Err(Error::msg("arm64 access to a place without its alignment"));
            }
            let imm12 = low >> scale;
            insn = (insn & 0xFFC0_03FF) | (imm12 << 10);
            image[at..][..4].copy_from_slice(&insn.to_le_bytes());
        }
        _ => return Err(Error::msg(format!("unsupported arm64 relocation {kind}"))),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Stack switching (AAPCS64, preserving full 128-bit q8..q15)
// ---------------------------------------------------------------------------

/// The words that `save` leaves: `x19` to `x30`, then `q8` to `q15`. Those of the
/// register that code has its context in, of the frame, and of the return address.
const SAVED: usize = 12 + 16;
const CONTEXT: usize = 9;
const FP: usize = 10;
const LR: usize = 11;

macro_rules! save {
    () => {
        concat!(
            "sub sp, sp, #224\n",
            "stp x19, x20, [sp, #0]\n",
            "stp x21, x22, [sp, #16]\n",
            "stp x23, x24, [sp, #32]\n",
            "stp x25, x26, [sp, #48]\n",
            "stp x27, x28, [sp, #64]\n",
            "stp x29, x30, [sp, #80]\n",
            "stp q8,  q9,  [sp, #96]\n",
            "stp q10, q11, [sp, #128]\n",
            "stp q12, q13, [sp, #160]\n",
            "stp q14, q15, [sp, #192]\n",
        )
    };
}

// `say` is how the code that runs until now left, which the call that takes its
// place gives.
macro_rules! switched {
    () => {
        concat!(
            "mov sp, x1\n",
            "mov w0, w2\n",
            "ldp q14, q15, [sp, #192]\n",
            "ldp q12, q13, [sp, #160]\n",
            "ldp q10, q11, [sp, #128]\n",
            "ldp q8,  q9,  [sp, #96]\n",
            "ldp x29, x30, [sp, #80]\n",
            "ldp x27, x28, [sp, #64]\n",
            "ldp x25, x26, [sp, #48]\n",
            "ldp x23, x24, [sp, #32]\n",
            "ldp x21, x22, [sp, #16]\n",
            "ldp x19, x20, [sp, #0]\n",
            "add sp, sp, #224\n",
            "ret\n",
        )
    };
}

/// Leaves this stack, whose pointer goes to `from`, for the one at `to`, whose own
/// call of this gives `say` then.
///
/// # Safety
/// `to` is what a call of this wrote, or [`first`] gave, and is used once.
#[unsafe(naked)]
pub unsafe extern "C" fn switch(from: *mut usize, to: usize, say: u32) -> u32 {
    naked_asm!(save!(), "mov x9, sp", "str x9, [x0]", switched!())
}

/// [`switch`] for a stack that nothing goes on with: code that returned, or, by
/// `os/trap.c`, that trapped.
///
/// # Safety
/// That of [`switch`].
#[unsafe(naked)]
pub unsafe extern "C" fn switch_to(unused: usize, to: usize, say: u32) -> ! {
    naked_asm!(switched!())
}

// Compiled code's call of the host's function `number`, by the address of its
// activation in the first register: it leaves until the host goes on with it.
// The branch keeps the code's own return address, which a trace reads.
macro_rules! leave {
    () => {
        concat!(
            "stp x1, x2, [x0, #16]\n",
            "ldr x1, [x0], #8\n",
            "mov w2, #1\n",
            "b {switch}\n",
        )
    };
}

const _: () = {
    assert!(crate::layout::ACTIVATION < 0);
    assert!((-crate::layout::ACTIVATION).trailing_zeros() >= 12);
};
const ACTIVATION_PAGES: i64 = (-crate::layout::ACTIVATION) >> 12;

/// # Safety
/// Only compiled code calls it, with the heap's address.
#[unsafe(naked)]
pub unsafe extern "C" fn call_host(heap: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "sub x0, x0, #{pages}, lsl #12",
        "ldr x0, [x0]",
        leave!(),
        pages = const ACTIVATION_PAGES,
        switch = sym switch,
    )
}

/// # Safety
/// Only native-pointer compiled code calls it, with its `VmCtx`'s address.
#[unsafe(naked)]
pub unsafe extern "C" fn call_host_native(vmctx: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!("ldr x0, [x0]", leave!(), switch = sym switch)
}

/// Where the first switch to a stack goes: it calls the entry, and leaves for good.
#[unsafe(naked)]
unsafe extern "C" fn start() {
    naked_asm!(
        "ldp x9, x0, [sp]",
        "ldr x1, [sp, #16]",
        "blr x9",
        "ldr x0, [sp, #24]",
        "ldr x1, [x0]",
        "mov w2, #0",
        "b {to}",
        to = sym switch_to,
    )
}

/// Makes the stack that ends at `stack` look as if it had left right before
/// `entry(callee, buffer)`, with `context` in its register, and gives its pointer.
///
/// # Safety
/// The stack is `activation`'s, and nothing uses it below `stack`, a multiple of 16.
pub unsafe fn first(
    activation: *mut Activation,
    stack: usize,
    [entry, callee, buffer, context]: [usize; 4],
) -> usize {
    debug_assert!(stack.is_multiple_of(16));
    let mut words = [0; SAVED + 4];
    words[CONTEXT] = context;
    words[LR] = start as *const () as usize;
    // The arguments are above, as what they are in is not kept by a switch.
    words[SAVED..].copy_from_slice(&[entry, callee, buffer, activation as usize]);
    let to = stack - size_of_val(&words);
    // SAFETY: the caller's promise.
    unsafe { (to as *mut [usize; SAVED + 4]).write(words) };
    to
}

// ---------------------------------------------------------------------------
// C bulk memory wrappers preserving full 128-bit q8..q15
// ---------------------------------------------------------------------------

macro_rules! keeps_vectors {
    ($name:ident, $target:path, $second:ty) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name(dst: *mut u8, with: $second, len: usize) -> *mut u8 {
            naked_asm!(
                "stp x29, x30, [sp, #-144]!",
                "mov x29, sp",
                "stp q8,  q9,  [sp, #16]",
                "stp q10, q11, [sp, #48]",
                "stp q12, q13, [sp, #80]",
                "stp q14, q15, [sp, #112]",
                "bl {target}",
                "ldp q14, q15, [sp, #112]",
                "ldp q12, q13, [sp, #80]",
                "ldp q10, q11, [sp, #48]",
                "ldp q8,  q9,  [sp, #16]",
                "ldp x29, x30, [sp], #144",
                "ret",
                target = sym $target,
            )
        }
    };
}
keeps_vectors!(memmove_wrap, libc::memmove, *const u8);
keeps_vectors!(memset_wrap, libc::memset, i32);

/// Address of the bulk memory copy helper called by compiled code.
pub fn copy_fn() -> u64 {
    memmove_wrap as *const () as u64
}

/// Address of the bulk memory fill helper called by compiled code.
pub fn fill_fn() -> u64 {
    memset_wrap as *const () as u64
}

// ---------------------------------------------------------------------------
// Stack unwinding (AAPCS64 frame-pointer chain)
// ---------------------------------------------------------------------------

/// Where `call_host` saved its caller's `x29` and `x30`.
/// Where code was that faulted.
pub fn trace_fault_at(fault: &Fault) -> At {
    At {
        pc: fault.pc,
        stack: fault.stack,
        fp: fault.registers[29],
        lr: fault.registers[30],
    }
}

pub fn trace_call_at(code: usize, stack: &Stack) -> Option<At> {
    let fp = stack.read(code + 8 * FP)?;
    let lr = stack.read(code + 8 * LR)?;
    Some(At {
        pc: lr.wrapping_sub(1),
        stack: code + 8 * SAVED,
        fp,
        lr: 0,
    })
}

/// The caller of a module's code.
pub fn caller(stack: &Stack, at: At, module: &Module) -> Option<At> {
    match module.0.returns(at.pc)? {
        Return::Framed(_) => {
            let caller_fp = stack.read(at.fp)?;
            let caller_lr = stack.read(at.fp + 8)?;
            Some(At {
                pc: caller_lr.wrapping_sub(1),
                stack: at.fp + 16,
                fp: caller_fp,
                lr: 0,
            })
        }
        Return::Unframed(_) => (at.lr != 0).then(|| At {
            pc: at.lr.wrapping_sub(1),
            stack: at.stack,
            fp: at.fp,
            lr: 0,
        }),
    }
}

/// The caller of a C builtin (`memmove`/`memset`): check `x30` first, then
/// walk the `x29` frame-pointer chain back into Wasm code.
pub fn from_c(stack: &Stack, at: At) -> Option<At> {
    if at.lr != 0 && module_at(at.lr.wrapping_sub(1)).is_some() {
        return Some(At {
            pc: at.lr.wrapping_sub(1),
            stack: at.stack,
            fp: at.fp,
            lr: 0,
        });
    }
    // It ends: each frame is above the last one, and the stack has an end.
    let mut fp = at.fp;
    loop {
        let next_fp = stack.read(fp)?;
        let lr = stack.read(fp + 8)?;
        if module_at(lr.wrapping_sub(1)).is_some() {
            return Some(At {
                pc: lr.wrapping_sub(1),
                stack: fp + 16,
                fp: next_fp,
                lr: 0,
            });
        }
        if next_fp <= fp {
            return None;
        }
        fp = next_fp;
    }
}

// ---------------------------------------------------------------------------
// Hardware trap inspection
// ---------------------------------------------------------------------------

/// The trap that the instruction of a fault names, if it is no access of memory:
/// `udf #0x100 + code` (`vendor/qbe/arm64/enc.c`).
///
/// # Safety
/// The fault is of code that is still mapped.
pub unsafe fn named_trap(fault: &Fault) -> u64 {
    if !fault.pc.is_multiple_of(4) {
        return Trap::UnreachableCodeReached as u64;
    }
    // SAFETY: the caller's promise, and the place is aligned.
    let code = unsafe { (fault.pc as *const u32).read() };
    match code.checked_sub(0x100) {
        Some(code @ ..0x100) => code.into(),
        _ => Trap::UnreachableCodeReached as u64,
    }
}

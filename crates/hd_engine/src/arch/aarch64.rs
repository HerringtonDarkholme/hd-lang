//! ARM64 implementation of CPU primitives (AAPCS64, macOS and Linux).
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::CStr;

use crate::code::{Module, Return, module_at};
use crate::compile::meta::bad;
use crate::switch::Activation;
use crate::trace::{At, Stack};
use crate::{Error, Result};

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
        // Arm ARM DDI 0487 ("Concurrent modification and execution of
        // instructions"), following compiler-rt and Wasmtime: read CTR_EL0 once,
        // clean D-cache lines (`dc cvau`) unless IDC, `dsb ish`, invalidate
        // I-cache lines (`ic ivau`) unless DIC, `dsb ish`, `isb`.
        use std::arch::asm;
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

        static CTR_EL0: AtomicU64 = AtomicU64::new(0);
        let mut ctr = CTR_EL0.load(Relaxed);
        if ctr == 0 {
            // SAFETY: CTR_EL0 is readable from EL0 on Linux (trapped &
            // sanitized across heterogeneous cores by the kernel).
            unsafe {
                asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack, preserves_flags));
            }
            CTR_EL0.store(ctr, Relaxed);
        }
        let idc = ctr & (1 << 28) != 0;
        let dic = ctr & (1 << 29) != 0;
        let dmin_line = 4usize << ((ctr >> 16) & 15);
        let imin_line = 4usize << (ctr & 15);
        let begin = start as usize;
        let end = begin.saturating_add(len);

        if !idc {
            let mut addr = begin & !(dmin_line - 1);
            while addr < end {
                // SAFETY: caller guarantees `[start, start + len)` is mapped.
                unsafe { asm!("dc cvau, {}", in(reg) addr, options(nostack, preserves_flags)) };
                addr = addr.wrapping_add(dmin_line);
            }
        }
        // SAFETY: barrier ordering data cache clean before icache invalidation.
        unsafe { asm!("dsb ish", options(nostack, preserves_flags)) };
        if !dic {
            let mut addr = begin & !(imin_line - 1);
            while addr < end {
                // SAFETY: caller guarantees `[start, start + len)` is mapped.
                unsafe { asm!("ic ivau, {}", in(reg) addr, options(nostack, preserves_flags)) };
                addr = addr.wrapping_add(imin_line);
            }
            // SAFETY: barrier ordering icache invalidation before `isb`.
            unsafe { asm!("dsb ish", options(nostack, preserves_flags)) };
        }
        // SAFETY: synchronizes instruction stream on this core.
        unsafe { asm!("isb", options(nostack, preserves_flags)) };
    }
}

pub fn supported_relocation(kind: u16) -> bool {
    matches!(kind, PC32 | AARCH64_CALL26 | AARCH64_ADRP21 | AARCH64_ADD12)
}

pub fn apply_relocation(image: &mut [u8], at: usize, to: usize, add: i64, kind: u16) -> Result<()> {
    debug_assert!(supported_relocation(kind));
    let at_i = i64::try_from(at).map_err(bad)?;
    let to_i = i64::try_from(to).map_err(bad)?;
    match kind {
        PC32 => {
            let value = i32::try_from(to_i + add - at_i).map_err(bad)?;
            image[at..][..4].copy_from_slice(&value.to_le_bytes());
        }
        AARCH64_CALL26 => {
            let delta = to_i + add - at_i;
            if delta & 3 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) {
                return Err(Error::msg("arm64 branch target out of 128 MiB range"));
            }
            let mut insn = u32::from_le_bytes(image[at..][..4].try_into().map_err(bad)?);
            let imm26 = ((delta >> 2).cast_unsigned() as u32) & 0x03FF_FFFF;
            insn = (insn & 0xFC00_0000) | imm26;
            image[at..][..4].copy_from_slice(&insn.to_le_bytes());
        }
        AARCH64_ADRP21 => {
            let target = (to_i + add).cast_unsigned();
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
            let target = (to_i + add).cast_unsigned();
            let imm12 = (target & 0xFFF) as u32;
            let mut insn = u32::from_le_bytes(image[at..][..4].try_into().map_err(bad)?);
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

/// Save frame size: `x19..x30` (12 * 8 = 96) + `q8..q15` (8 * 16 = 128) = 224.
const SAVE_SIZE: usize = 224;
const SAVE_FP: usize = 80;
const SAVE_LR: usize = 88;

const _: () = {
    assert!(crate::layout::ACTIVATION < 0);
    assert!((-crate::layout::ACTIVATION).trailing_zeros() >= 12);
};
const ACTIVATION_PAGES: i64 = (-crate::layout::ACTIVATION) >> 12;

macro_rules! save_regs {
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

macro_rules! restore_regs {
    () => {
        concat!(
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
        )
    };
}

macro_rules! leave {
    ($status:literal) => {
        concat!(
            "ldr x9, [x0]\n",
            "mov sp, x9\n",
            "mov w0, #",
            $status,
            "\n",
            restore_regs!(),
            "ret\n",
        )
    };
}

/// Runs `entry(callee, buffer)` on the stack that ends at `stack`, aligned to
/// 16 bytes, for the memory at `heap`.
///
/// # Safety
/// `entry` is of `callee`'s type, and all of it is of one live instance.
#[unsafe(naked)]
pub unsafe extern "C" fn enter(
    activation: *mut Activation,
    stack: usize,
    entry: *const u8,
    callee: *const u8,
    buffer: *mut u128,
    heap: *mut u8,
) -> u32 {
    naked_asm!(
        save_regs!(),
        "mov x9, sp",
        "str x9, [x0]",
        "mov sp, x1",
        "stp x0, xzr, [sp, #-16]!",
        "mov x29, #0",
        "mov x28, x5",
        "mov x9, x2",
        "mov x0, x3",
        "mov x1, x4",
        "blr x9",
        "ldr x0, [sp]",
        leave!("0"),
    )
}

/// Compiled code's call of the host's function `number`: it leaves until
/// [`resume`].
///
/// # Safety
/// Only compiled code calls it, with the heap's address.
#[unsafe(naked)]
pub unsafe extern "C" fn call_host(heap: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "sub x0, x0, #{pages}, lsl #12",
        "ldr x0, [x0]",
        save_regs!(),
        "mov x9, sp",
        "str x9, [x0, #8]",
        "str x1, [x0, #16]",
        "str x2, [x0, #24]",
        leave!("1"),
        pages = const ACTIVATION_PAGES,
    )
}

/// Goes on with the code that left by [`call_host`].
///
/// # Safety
/// `activation` is of such code, and its host function has answered.
#[unsafe(naked)]
pub unsafe extern "C" fn resume(activation: *mut Activation) -> u32 {
    naked_asm!(
        save_regs!(),
        "mov x9, sp",
        "str x9, [x0]",
        "ldr x9, [x0, #8]",
        "mov sp, x9",
        restore_regs!(),
        "ret",
    )
}

/// Where the signal handler sends a thread whose code trapped, with the
/// activation in `x0`.
///
/// # Safety
/// The thread runs the code of that activation.
#[unsafe(naked)]
pub unsafe extern "C" fn leave_trapped() {
    naked_asm!(leave!("2"))
}

// ---------------------------------------------------------------------------
// C bulk memory wrappers preserving full 128-bit q8..q15
// ---------------------------------------------------------------------------

#[unsafe(naked)]
unsafe extern "C" fn memmove_wrap(dst: *mut u8, src: *const u8, len: usize) -> *mut u8 {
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
        target = sym libc::memmove,
    )
}

#[unsafe(naked)]
unsafe extern "C" fn memset_wrap(dst: *mut u8, byte: i32, len: usize) -> *mut u8 {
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
        target = sym libc::memset,
    )
}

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
pub fn trace_call_at(code: usize, stack: &Stack) -> Option<At> {
    let fp = stack.read(code + SAVE_FP)?;
    let lr = stack.read(code + SAVE_LR)?;
    Some(At {
        pc: lr.wrapping_sub(1),
        stack: code + SAVE_SIZE,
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
// Hardware trap inspection (`udf #imm16`)
// ---------------------------------------------------------------------------

/// Decodes a faulting ARM64 `SIGILL` instruction at `pc`: `udf #0x100+code`
/// carries the trap discriminant directly.
///
/// # Safety
/// `pc` points to a mapped 4-byte aligned ARM64 instruction that raised `SIGILL`.
pub unsafe fn decode_trap_insn(pc: usize) -> u64 {
    if !pc.is_multiple_of(4) {
        return crate::Trap::UnreachableCodeReached as u64;
    }
    // SAFETY: faulting instruction address is mapped and 4-byte aligned.
    let insn = unsafe { (pc as *const u32).read() };
    if insn & 0xFFFF_0000 == 0 && (insn & 0xFFFF) >= 0x100 {
        u64::from((insn & 0xFFFF) - 0x100)
    } else {
        crate::Trap::UnreachableCodeReached as u64
    }
}

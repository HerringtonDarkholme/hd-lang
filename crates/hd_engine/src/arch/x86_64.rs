//! x86-64 implementation of CPU primitives (System V AMD64 and Win64).
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::CStr;

use crate::code::{Module, Return, module_at};
use crate::compile::meta::bad;
use crate::switch::Activation;
use crate::trace::{At, Stack};
use crate::{Error, Result};

/// The QBE target name for this CPU and OS.
#[cfg(target_os = "windows")]
pub const QBE_TARGET: &CStr = c"amd64_win";
#[cfg(not(target_os = "windows"))]
pub const QBE_TARGET: &CStr = c"amd64_sysv";

/// Padding byte between compiled functions (`int3`).
pub const CODE_PAD: u8 = 0xCC;

/// 2-byte x86-64 illegal trap instruction (`ud2`) paired with a PC-indexed
/// [`crate::TrapTable`] so native-pointer modules need zero `BELOW` guard pages.
#[allow(dead_code, reason = "used by x86-64 native codegen and trap tests")]
pub const UD2: [u8; 2] = [0x0F, 0x0B];

/// Relocations emitted in x86-64 code: PC-relative 32-bit calls and addresses.
const PC32: u16 = 4;
const PLT32: u16 = 5;

/// Verifies the CPU supports the instructions QBE's x86-64 backend emits:
/// SSE4.2, `popcnt`, `lzcnt` and `tzcnt`.
///
/// It runs `lzcnt` and `tzcnt`, which an older processor takes for `bsr` and
/// `bsf` and answers wrong, without a fault. Each processor that has `tzcnt`
/// (Intel's since Haswell, AMD's since Piledriver and Jaguar) has the other
/// two. Asking by `cpuid` is a trap to the hypervisor for each question, and
/// `std`'s detection asks for everything: a sixth of a small program's start
/// on a virtual machine.
pub fn check_cpu() -> Result<()> {
    let (zeros, ones): (u32, u32);
    // SAFETY: any x86-64 processor runs these, as said above, and they change
    // nothing but these registers and the flags.
    unsafe {
        std::arch::asm!(
            "lzcnt {zeros:e}, {one:e}",
            "xor {ones:e}, {ones:e}",
            "tzcnt {ones:e}, {none:e}",
            one = in(reg) 1_u32,
            none = in(reg) 0_u32,
            zeros = out(reg) zeros,
            ones = out(reg) ones,
            options(pure, nomem, nostack),
        );
    }
    // `bsr` finds the one at bit 0, and `bsf` finds nothing in 0.
    if zeros != 31 || ones != 32 {
        return Err(Error::msg(
            "the processor is too old: it needs SSE4.2, popcnt, lzcnt and tzcnt",
        ));
    }
    Ok(())
}

/// x86-64 has coherent instruction caches on Linux/macOS; Windows uses
/// `FlushInstructionCache` directly in `os::windows`.
#[cfg(not(target_os = "windows"))]
pub fn flush_icache(_start: *const u8, _len: usize) {}

pub fn supported_relocation(kind: u16) -> bool {
    matches!(kind, PC32 | PLT32)
}

pub fn apply_relocation(image: &mut [u8], at: usize, to: usize, add: i64, kind: u16) -> Result<()> {
    debug_assert!(supported_relocation(kind));
    let value = i64::try_from(to).map_err(bad)? + add - i64::try_from(at).map_err(bad)?;
    let value = i32::try_from(value).map_err(bad)?;
    image[at..][..4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

// ---------------------------------------------------------------------------
// Stack switching (System V AMD64)
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "windows"))]
macro_rules! leave {
    ($status:literal) => {
        concat!(
            "mov rsp, [rdi]\n",
            "mov eax, ",
            $status,
            "\n",
            "pop r15\npop r14\npop r13\npop r12\npop rbx\npop rbp\n",
            "pop rcx\njmp rcx\n",
        )
    };
}

/// Runs `entry(callee, buffer)` on the stack that ends at `stack`, aligned to
/// 16 bytes, for the memory at `heap`.
///
/// # Safety
/// `entry` is of `callee`'s type, and all of it is of one live instance.
#[cfg(not(target_os = "windows"))]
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
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "push rdi",
        "push rdi",
        "mov r15, r9",
        "mov rax, rdx",
        "mov rdi, rcx",
        "mov rsi, r8",
        "call rax",
        "pop rdi",
        leave!("0"),
    )
}

/// Compiled code's call of the host's function `number`: it leaves until
/// [`resume`].
///
/// # Safety
/// Only compiled code calls it, with the heap's address.
#[cfg(not(target_os = "windows"))]
#[unsafe(naked)]
pub unsafe extern "C" fn call_host(heap: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "mov rdi, [rdi + {activation}]",
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15",
        "mov [rdi + 8], rsp",
        "mov [rdi + 16], rsi",
        "mov [rdi + 24], rdx",
        leave!("1"),
        activation = const crate::layout::ACTIVATION,
    )
}

/// Native-pointer compiled code's call of the host's function `number`: reads
/// `ACTIVATION` at offset 0 of `vmctx` (`rdi`) and leaves until [`resume`].
///
/// # Safety
/// Only native-pointer compiled code calls it, with its `VmCtx` base address.
#[cfg(not(target_os = "windows"))]
#[unsafe(naked)]
pub unsafe extern "C" fn call_host_native(vmctx: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "mov rdi, [rdi]",
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15",
        "mov [rdi + 8], rsp",
        "mov [rdi + 16], rsi",
        "mov [rdi + 24], rdx",
        leave!("1"),
    )
}

/// Goes on with the code that left by [`call_host`] or [`call_host_native`].
///
/// # Safety
/// `activation` is of such code, and its host function has answered.
#[cfg(not(target_os = "windows"))]
#[unsafe(naked)]
pub unsafe extern "C" fn resume(activation: *mut Activation) -> u32 {
    naked_asm!(
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15",
        "mov [rdi], rsp",
        "mov rsp, [rdi + 8]",
        "pop r15\npop r14\npop r13\npop r12\npop rbx\npop rbp",
        "pop rcx",
        "jmp rcx",
    )
}

/// Where the signal handler sends a thread whose code trapped, with the
/// activation in `rdi`.
///
/// # Safety
/// The thread runs the code of that activation.
#[cfg(not(target_os = "windows"))]
#[unsafe(naked)]
pub unsafe extern "C" fn leave_trapped() {
    naked_asm!(leave!("2"))
}

// ---------------------------------------------------------------------------
// Stack switching (Win64 ABI + Windows TIB stack limits)
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
const _: () = {
    assert!(std::mem::offset_of!(Activation, host) == 0);
    assert!(std::mem::offset_of!(Activation, code) == 8);
    assert!(std::mem::offset_of!(Activation, number) == 16);
    assert!(std::mem::offset_of!(Activation, buffer) == 24);
    assert!(std::mem::offset_of!(Activation, low) == 32);
    assert!(std::mem::offset_of!(Activation, high) == 40);
    assert!(std::mem::offset_of!(Activation, host_stack_base) == 88);
    assert!(std::mem::offset_of!(Activation, host_stack_limit) == 96);
    assert!(std::mem::offset_of!(Activation, host_dealloc_stack) == 104);
};

#[cfg(target_os = "windows")]
macro_rules! save_regs {
    () => {
        concat!(
            "sub rsp, 232\n",
            "movaps [rsp + 0], xmm6\n",
            "movaps [rsp + 16], xmm7\n",
            "movaps [rsp + 32], xmm8\n",
            "movaps [rsp + 48], xmm9\n",
            "movaps [rsp + 64], xmm10\n",
            "movaps [rsp + 80], xmm11\n",
            "movaps [rsp + 96], xmm12\n",
            "movaps [rsp + 112], xmm13\n",
            "movaps [rsp + 128], xmm14\n",
            "movaps [rsp + 144], xmm15\n",
            "mov [rsp + 168], rbx\n",
            "mov [rsp + 176], rdi\n",
            "mov [rsp + 184], rsi\n",
            "mov [rsp + 192], r12\n",
            "mov [rsp + 200], r13\n",
            "mov [rsp + 208], r14\n",
            "mov [rsp + 216], r15\n",
            "mov [rsp + 224], rbp\n",
        )
    };
}

#[cfg(target_os = "windows")]
macro_rules! restore_regs {
    () => {
        concat!(
            "mov rbp, [rsp + 224]\n",
            "mov r15, [rsp + 216]\n",
            "mov r14, [rsp + 208]\n",
            "mov r13, [rsp + 200]\n",
            "mov r12, [rsp + 192]\n",
            "mov rsi, [rsp + 184]\n",
            "mov rdi, [rsp + 176]\n",
            "mov rbx, [rsp + 168]\n",
            "movaps xmm15, [rsp + 144]\n",
            "movaps xmm14, [rsp + 128]\n",
            "movaps xmm13, [rsp + 112]\n",
            "movaps xmm12, [rsp + 96]\n",
            "movaps xmm11, [rsp + 80]\n",
            "movaps xmm10, [rsp + 64]\n",
            "movaps xmm9, [rsp + 48]\n",
            "movaps xmm8, [rsp + 32]\n",
            "movaps xmm7, [rsp + 16]\n",
            "movaps xmm6, [rsp + 0]\n",
            "add rsp, 232\n",
        )
    };
}

#[cfg(target_os = "windows")]
macro_rules! enter_tib {
    () => {
        concat!(
            "mov rax, gs:[0x08]\n",
            "mov [rcx + 88], rax\n",
            "mov rax, gs:[0x10]\n",
            "mov [rcx + 96], rax\n",
            "mov rax, gs:[0x1478]\n",
            "mov [rcx + 104], rax\n",
            "mov rax, [rcx + 40]\n",
            "mov gs:[0x08], rax\n",
            "mov rax, [rcx + 32]\n",
            "add rax, {guard}\n",
            "mov gs:[0x10], rax\n",
            "mov gs:[0x1478], rax\n",
        )
    };
}

#[cfg(target_os = "windows")]
macro_rules! leave {
    ($status:literal) => {
        concat!(
            "mov rax, [rcx + 88]\n",
            "mov gs:[0x08], rax\n",
            "mov rax, [rcx + 96]\n",
            "mov gs:[0x10], rax\n",
            "mov rax, [rcx + 104]\n",
            "mov gs:[0x1478], rax\n",
            "mov rsp, [rcx]\n",
            "mov eax, ",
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
#[cfg(target_os = "windows")]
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
        "mov r10, [rsp + 40]",
        "mov r11, [rsp + 48]",
        save_regs!(),
        "mov [rcx], rsp",
        "mov rsp, rdx",
        enter_tib!(),
        "sub rsp, 48",
        "mov [rsp + 32], rcx",
        "xor ebp, ebp",
        "mov r15, r11",
        "mov rax, r8",
        "mov rcx, r9",
        "mov rdx, r10",
        "call rax",
        "mov rcx, [rsp + 32]",
        leave!("0"),
        guard = const crate::store::GUARD,
    )
}

/// Compiled code's call of the host's function `number`: it leaves until
/// [`resume`].
///
/// # Safety
/// Only compiled code calls it, with the heap's address.
#[cfg(target_os = "windows")]
#[unsafe(naked)]
pub unsafe extern "C" fn call_host(heap: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "mov rcx, [rcx + {activation}]",
        save_regs!(),
        "mov [rcx + 8], rsp",
        "mov [rcx + 16], rdx",
        "mov [rcx + 24], r8",
        leave!("1"),
        activation = const crate::layout::ACTIVATION,
    )
}

/// Native-pointer compiled code's call of the host's function `number`: reads
/// `ACTIVATION` at offset 0 of `vmctx` (`rcx`) and leaves until [`resume`].
///
/// # Safety
/// Only native-pointer compiled code calls it, with its `VmCtx` base address.
#[cfg(target_os = "windows")]
#[unsafe(naked)]
pub unsafe extern "C" fn call_host_native(vmctx: *mut u8, number: u64, buffer: *mut u128) {
    naked_asm!(
        "mov rcx, [rcx]",
        save_regs!(),
        "mov [rcx + 8], rsp",
        "mov [rcx + 16], rdx",
        "mov [rcx + 24], r8",
        leave!("1"),
    )
}

/// Goes on with the code that left by [`call_host`] or [`call_host_native`].
///
/// # Safety
/// `activation` is of such code, and its host function has answered.
#[cfg(target_os = "windows")]
#[unsafe(naked)]
pub unsafe extern "C" fn resume(activation: *mut Activation) -> u32 {
    naked_asm!(
        save_regs!(),
        "mov [rcx], rsp",
        "mov rsp, [rcx + 8]",
        enter_tib!(),
        restore_regs!(),
        "ret",
        guard = const crate::store::GUARD,
    )
}

/// Where the vectored exception handler sends a thread whose code trapped,
/// with the activation in `rcx`.
///
/// # Safety
/// The thread runs the code of that activation.
#[cfg(target_os = "windows")]
#[unsafe(naked)]
pub unsafe extern "C" fn leave_trapped() {
    naked_asm!(leave!("2"))
}

// ---------------------------------------------------------------------------
// Stack unwinding
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn memmove(
        dst: *mut std::ffi::c_void,
        src: *const std::ffi::c_void,
        len: usize,
    ) -> *mut std::ffi::c_void;
    fn memset(
        dst: *mut std::ffi::c_void,
        byte: std::ffi::c_int,
        len: usize,
    ) -> *mut std::ffi::c_void;
}

/// Address of C's `memmove`, called by compiled code on its own stack.
pub fn copy_fn() -> u64 {
    memmove as *const () as u64
}

/// Address of C's `memset`, called by compiled code on its own stack.
pub fn fill_fn() -> u64 {
    memset as *const () as u64
}

/// Where `call_host` left its caller's `rbp` and return address, above the
/// registers that it saved: 6 pushed ones on System V.
#[cfg(not(target_os = "windows"))]
const SAVED_FP: usize = 40;
#[cfg(target_os = "windows")]
const SAVED_FP: usize = 224;

pub fn trace_call_at(code: usize, stack: &Stack) -> Option<At> {
    let fp = stack.read(code + SAVED_FP)?;
    returned(stack, code + SAVED_FP + 8, fp)
}

fn returned(stack: &Stack, place: usize, fp: usize) -> Option<At> {
    Some(At {
        pc: stack.read(place)?.wrapping_sub(1),
        stack: place + 8,
        fp,
        lr: 0,
    })
}

/// Bytes of `amd64_encprobe` in `vendor/qbe/amd64/enc.c`.
const PROBE: usize = 31;

/// The caller of a module's code. A function has its frame size, or keeps it
/// in `rbp` (`u32::MAX`), or has not made its frame yet.
pub fn caller(stack: &Stack, at: At, module: &Module) -> Option<At> {
    let mut code = match module.0.returns(at.pc)? {
        Return::Framed(u32::MAX) => return returned(stack, at.fp + 8, stack.read(at.fp)?),
        Return::Framed(size) => return returned(stack, at.stack + size as usize, at.fp),
        Return::Unframed(code) => code,
    };
    // The stack may have ended while the function saved its registers: what
    // it has done of `push register` and `sub rsp, n` counts.
    let (mut size, mut rbp) = (0, None);
    loop {
        (code, size) = match *code {
            [push @ (0x53 | 0x55..=0x57), ref rest @ ..] => {
                if push == 0x55 {
                    rbp = Some(size + 8);
                }
                (rest, size + 8)
            }
            [0x41, 0x54..=0x57, ref rest @ ..] => (rest, size + 8),
            // mov rbp, rsp
            [0x48, 0x89, 0xE5, ref rest @ ..] => (rest, size),
            [0x48, 0x83, 0xEC, n, ref rest @ ..] => (rest, size + usize::from(n)),
            [0x48, 0x81, 0xEC, a, b, c, d, ref rest @ ..] => {
                (rest, size + u32::from_le_bytes([a, b, c, d]) as usize)
            }
            // Windows' probe of a big frame's pages (`amd64_encprobe`).
            [0x4C, 0x8D, 0x94, 0x24, _, _, _, _, 0x49, 0x89, 0xE3, ..] if code.len() >= PROBE => {
                (&code[PROBE..], size)
            }
            _ => break,
        };
    }
    let place = at.stack + size;
    let fp = rbp.and_then(|below| stack.read(place - below));
    returned(stack, place, fp.unwrap_or(at.fp))
}

/// The caller of a C builtin (which has no frame of ours): its return address
/// is the first code address on the stack.
pub fn from_c(stack: &Stack, at: At) -> Option<At> {
    (0..64).map(|k| at.stack + 8 * k).find_map(|place| {
        module_at(stack.read(place)?.wrapping_sub(1))?;
        returned(stack, place, at.fp)
    })
}

// ---------------------------------------------------------------------------
// Hardware trap inspection
// ---------------------------------------------------------------------------

/// Decodes a faulting x86-64 `SIGILL` / `EXCEPTION_ILLEGAL_INSTRUCTION` at
/// `rip` by binary-searching the active module's PC-indexed trap table.
/// Lock-free and async-signal-safe; falls back to `Trap::UnreachableCodeReached`
/// on miss inside the active module, or `TRAP_LOOKUP_SIGILL` for cross-module
/// resolution outside signal context.
///
/// # Safety
/// If `activation.traps_len > 0`, `activation.traps_ptr` must point to
/// `activation.traps_len` live, sorted `[[u8; 4]; 2]` trap-table rows.
pub unsafe fn decode_trap_sigill(rip: usize, activation: &Activation) -> u64 {
    let rows = if activation.traps_len > 0 && !activation.traps_ptr.is_null() {
        // SAFETY: caller guarantees the active module's trap table is live.
        unsafe { std::slice::from_raw_parts(activation.traps_ptr, activation.traps_len) }
    } else {
        &[]
    };
    crate::trap::decode_pc_trap(rip, activation.code_base, activation.code_len, rows)
}

/// Whether the divisor of the `idiv`/`div` instruction at `rip` is zero:
/// the other reason for a division fault is a quotient that overflows.
/// `reg(n)` returns register `n` in x86-64 encoding order (`0 = rax .. 15 = r15`).
///
/// # Safety
/// `rip` points to a mapped x86-64 `idiv`/`div` instruction that just faulted.
pub unsafe fn divides_by_zero(rip: usize, reg: impl Fn(u8) -> i64) -> bool {
    let mut at = rip as *const u8;
    // SAFETY: an instruction's bytes and its operand are mapped, or it had
    // not come to divide.
    unsafe {
        let mut next = || {
            let byte = *at;
            at = at.add(1);
            byte
        };
        let mut byte = next();
        let mut rex = 0;
        if byte & 0xF0 == 0x40 {
            rex = byte;
            byte = next();
        }
        debug_assert_eq!(byte, 0xF7);
        let wide = rex & 8 != 0;
        let mode = next();
        let base = mode & 7;
        let value = if mode >> 6 == 3 {
            reg(base | (rex & 1) << 3)
        } else {
            let mut address = 0;
            let mut based = true;
            if base == 4 {
                let scaled = next();
                let index = scaled >> 3 & 7 | (rex & 2) << 2;
                if index != 4 {
                    address += reg(index) << (scaled >> 6);
                }
                based = scaled & 7 != 5 || mode >> 6 != 0;
                if based {
                    address += reg(scaled & 7 | (rex & 1) << 3);
                }
            } else {
                address += reg(base | (rex & 1) << 3);
            }
            address += match mode >> 6 {
                0 if based => 0,
                1 => i64::from(next().cast_signed()),
                _ => i64::from(i32::from_le_bytes([next(), next(), next(), next()])),
            };
            let at = address as *const i64;
            if wide {
                at.read_unaligned()
            } else {
                at.cast::<u32>().read_unaligned().into()
            }
        };
        if wide {
            value == 0
        } else {
            value.cast_unsigned() as u32 == 0
        }
    }
}

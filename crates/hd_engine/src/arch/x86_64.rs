//! x86-64 implementation of CPU primitives (System V AMD64 and Win64).
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::CStr;

use crate::code::{Module, Return, module_at};
use crate::compile::meta::bad;
use crate::switch::{Activation, Fault};
use crate::trace::{At, Stack};
use crate::{Error, Result, Trap};

/// The QBE target name for this CPU and OS.
#[cfg(target_os = "windows")]
pub const QBE_TARGET: &CStr = c"amd64_win";
#[cfg(not(target_os = "windows"))]
pub const QBE_TARGET: &CStr = c"amd64_sysv";

/// Padding byte between compiled functions (`int3`).
pub const CODE_PAD: u8 = 0xCC;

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
// Stack switching
// ---------------------------------------------------------------------------

// What a call keeps, the last pushed first. System V: 6 registers.
#[cfg(not(target_os = "windows"))]
macro_rules! save {
    () => {
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15\n"
    };
}
#[cfg(not(target_os = "windows"))]
macro_rules! restore {
    () => {
        "pop r15\npop r14\npop r13\npop r12\npop rbx\npop rbp\n"
    };
}

// Win64: `xmm6` to `xmm15` too, and the stack's limits in the thread's block
// (`StackBase`, `StackLimit`, `DeallocationStack`), which the system reads.
#[cfg(target_os = "windows")]
macro_rules! save {
    () => {
        concat!(
            "push rbp\npush rbx\npush rdi\npush rsi\n",
            "push r12\npush r13\npush r14\npush r15\n",
            "push qword ptr gs:[0x08]\npush qword ptr gs:[0x10]\n",
            "push qword ptr gs:[0x1478]\n",
            "sub rsp, 160\n",
            "movaps [rsp], xmm6\nmovaps [rsp + 16], xmm7\n",
            "movaps [rsp + 32], xmm8\nmovaps [rsp + 48], xmm9\n",
            "movaps [rsp + 64], xmm10\nmovaps [rsp + 80], xmm11\n",
            "movaps [rsp + 96], xmm12\nmovaps [rsp + 112], xmm13\n",
            "movaps [rsp + 128], xmm14\nmovaps [rsp + 144], xmm15\n",
        )
    };
}
#[cfg(target_os = "windows")]
macro_rules! restore {
    () => {
        concat!(
            "movaps xmm6, [rsp]\nmovaps xmm7, [rsp + 16]\n",
            "movaps xmm8, [rsp + 32]\nmovaps xmm9, [rsp + 48]\n",
            "movaps xmm10, [rsp + 64]\nmovaps xmm11, [rsp + 80]\n",
            "movaps xmm12, [rsp + 96]\nmovaps xmm13, [rsp + 112]\n",
            "movaps xmm14, [rsp + 128]\nmovaps xmm15, [rsp + 144]\n",
            "add rsp, 160\n",
            "pop qword ptr gs:[0x1478]\n",
            "pop qword ptr gs:[0x10]\npop qword ptr gs:[0x08]\n",
            "pop r15\npop r14\npop r13\npop r12\n",
            "pop rsi\npop rdi\npop rbx\npop rbp\n",
        )
    };
}

/// The words that `save` leaves below the return address, of which `rbp` is the
/// last, and the place among them of the register that code has its context in.
#[cfg(not(target_os = "windows"))]
const SAVED: usize = 6;
#[cfg(not(target_os = "windows"))]
const CONTEXT: usize = 0;
#[cfg(target_os = "windows")]
const SAVED: usize = 31;
#[cfg(target_os = "windows")]
const CONTEXT: usize = 23;

// `say` is how the code that runs until now left, which the call that takes its
// place gives. The return is a jump, as its address is of another stack's call.
#[cfg(not(target_os = "windows"))]
macro_rules! switched {
    () => {
        concat!(
            "mov rsp, rsi\nmov eax, edx\n",
            restore!(),
            "pop rcx\njmp rcx\n"
        )
    };
}
#[cfg(target_os = "windows")]
macro_rules! switched {
    () => {
        concat!(
            "mov rsp, rdx\nmov eax, r8d\n",
            restore!(),
            "pop rcx\njmp rcx\n"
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
    #[cfg(not(target_os = "windows"))]
    naked_asm!(save!(), "mov [rdi], rsp", switched!());
    #[cfg(target_os = "windows")]
    naked_asm!(save!(), "mov [rcx], rsp", switched!());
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
// The jump keeps the code's own return address on top, where a trace reads it.
#[cfg(not(target_os = "windows"))]
macro_rules! leave {
    () => {
        concat!(
            "mov [rdi + 16], rsi\nmov [rdi + 24], rdx\n",
            "mov rsi, [rdi]\nadd rdi, 8\nmov edx, 1\njmp {switch}\n",
        )
    };
}
#[cfg(target_os = "windows")]
macro_rules! leave {
    () => {
        concat!(
            "mov [rcx + 16], rdx\nmov [rcx + 24], r8\n",
            "mov rdx, [rcx]\nadd rcx, 8\nmov r8d, 1\njmp {switch}\n",
        )
    };
}

/// # Safety
/// Only compiled code calls it, with the heap's address.
#[unsafe(naked)]
pub unsafe extern "C" fn call_host(heap: *mut u8, number: u64, buffer: *mut u128) {
    #[cfg(not(target_os = "windows"))]
    naked_asm!("mov rdi, [rdi + {at}]", leave!(), at = const crate::layout::ACTIVATION, switch = sym switch);
    #[cfg(target_os = "windows")]
    naked_asm!("mov rcx, [rcx + {at}]", leave!(), at = const crate::layout::ACTIVATION, switch = sym switch);
}

/// # Safety
/// Only native-pointer compiled code calls it, with its `VmCtx`'s address.
#[unsafe(naked)]
pub unsafe extern "C" fn call_host_native(vmctx: *mut u8, number: u64, buffer: *mut u128) {
    #[cfg(not(target_os = "windows"))]
    naked_asm!("mov rdi, [rdi]", leave!(), switch = sym switch);
    #[cfg(target_os = "windows")]
    naked_asm!("mov rcx, [rcx]", leave!(), switch = sym switch);
}

/// What [`first`] puts above the return address: the arguments, as what they are
/// in is not kept by a switch. Then room for the entry's own arguments on Win64.
const WORDS: usize = 8;

/// Where the first switch to a stack goes: it calls the entry, and leaves for good.
#[unsafe(naked)]
unsafe extern "C" fn start() {
    #[cfg(not(target_os = "windows"))]
    naked_asm!(
        "mov rax, [rsp + 32]\nmov rdi, [rsp + 40]\nmov rsi, [rsp + 48]",
        "call rax",
        "mov rdi, [rsp + 56]\nmov rsi, [rdi]\nxor edx, edx",
        "jmp {to}",
        to = sym switch_to,
    );
    #[cfg(target_os = "windows")]
    naked_asm!(
        "mov rax, [rsp + 32]\nmov rcx, [rsp + 40]\nmov rdx, [rsp + 48]",
        "call rax",
        "mov rcx, [rsp + 56]\nmov rdx, [rcx]\nxor r8d, r8d",
        "jmp {to}",
        to = sym switch_to,
    );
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
    let mut words = [0; SAVED + 1 + WORDS];
    words[CONTEXT] = context;
    #[cfg(target_os = "windows")]
    {
        // SAFETY: the caller's promise.
        let Activation { low, high, .. } = unsafe { *activation };
        // The small stack of `crate::trap` has no guard.
        let guard = crate::store::GUARD;
        let limit = if high - low > guard { low + guard } else { low };
        (words[20], words[21], words[22]) = (limit, limit, high);
    }
    words[SAVED] = start as *const () as usize;
    words[SAVED + 5..].copy_from_slice(&[entry, callee, buffer, activation as usize]);
    let to = stack - size_of_val(&words);
    // SAFETY: the caller's promise.
    unsafe { (to as *mut [usize; SAVED + 1 + WORDS]).write(words) };
    to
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

/// Where `call_host` left its caller's `rbp`, which the return address is above.
const SAVED_FP: usize = 8 * (SAVED - 1);

/// Where code was that faulted.
pub fn trace_fault_at(fault: &Fault) -> At {
    At {
        pc: fault.pc,
        stack: fault.stack,
        fp: fault.registers[5],
        lr: 0,
    }
}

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

/// The trap that the instruction of a fault names, if it is no access of memory:
/// `ud2` is an `unreachable`, and a division has a divisor of zero or a quotient
/// that overflows.
///
/// # Safety
/// The fault is of code that is still mapped.
pub unsafe fn named_trap(fault: &Fault) -> u64 {
    if fault.kind != crate::trap::DIVIDE {
        return Trap::UnreachableCodeReached as u64;
    }
    // SAFETY: the caller's promise.
    if unsafe { divides_by_zero(fault) } {
        Trap::IntegerDivisionByZero as u64
    } else {
        Trap::IntegerOverflow as u64
    }
}

/// Whether the divisor of an `idiv` or `div` that faulted is zero.
///
/// # Safety
/// That of [`named_trap`].
unsafe fn divides_by_zero(fault: &Fault) -> bool {
    let reg = |n: u8| fault.registers[usize::from(n)].cast_signed() as i64;
    let mut at = fault.pc as *const u8;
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

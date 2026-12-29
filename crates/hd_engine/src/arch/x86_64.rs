//! x86-64 implementation of CPU primitives (System V AMD64).
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::CStr;

use crate::code::{Module, Return, module_at};
use crate::compile::meta::bad;
use crate::switch::Activation;
use crate::trace::{At, Stack};
use crate::{Error, Result};

/// The QBE target name for this CPU and OS.
pub const QBE_TARGET: &CStr = c"amd64_sysv";

/// Padding byte between compiled functions (`int3`).
pub const CODE_PAD: u8 = 0xCC;

/// Relocations emitted in x86-64 code: PC-relative 32-bit calls and addresses.
const PC32: u16 = 4;
const PLT32: u16 = 5;

/// Verifies the CPU supports the instructions QBE's x86-64 backend emits.
pub fn check_cpu() -> Result<()> {
    use std::arch::is_x86_feature_detected as has;
    if !(has!("sse4.2") && has!("popcnt") && has!("lzcnt") && has!("bmi1")) {
        return Err(Error::msg(
            "the processor is too old: it needs SSE4.2, popcnt, lzcnt and tzcnt",
        ));
    }
    Ok(())
}

/// x86-64 has coherent instruction caches.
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

/// Goes on with the code that left by [`call_host`].
///
/// # Safety
/// `activation` is of such code, and its host function has answered.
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
#[unsafe(naked)]
pub unsafe extern "C" fn leave_trapped() {
    naked_asm!(leave!("2"))
}

// ---------------------------------------------------------------------------
// Stack unwinding
// ---------------------------------------------------------------------------

/// Address of C's `memmove`, called by compiled code on its own stack.
pub fn copy_fn() -> u64 {
    libc::memmove as *const () as u64
}

/// Address of C's `memset`, called by compiled code on its own stack.
pub fn fill_fn() -> u64 {
    libc::memset as *const () as u64
}

/// Where `call_host` left its caller's return address: above the 6 pushed
/// callee-saved registers (`r15..rbx, rbp`).
pub fn trace_call_at(code: usize, stack: &Stack) -> Option<At> {
    stack.read(code + 48).map(|pc| At {
        pc: pc.wrapping_sub(1),
        stack: code + 56,
        fp: 0,
        lr: 0,
    })
}

fn returned(stack: &Stack, place: usize) -> Option<At> {
    Some(At {
        pc: stack.read(place)?.wrapping_sub(1),
        stack: place + 8,
        fp: 0,
        lr: 0,
    })
}

/// The caller of a module's code.
pub fn caller(stack: &Stack, at: At, module: &Module) -> Option<At> {
    let mut code = match module.0.returns(at.pc)? {
        Return::Framed(size) => return returned(stack, at.stack + size as usize),
        Return::Unframed(code) => code,
    };
    // The stack may have ended while the function saved its registers: what
    // it has done of `push register` and `sub rsp, n` counts.
    let mut size = 0;
    loop {
        (code, size) = match *code {
            [0x53 | 0x55, ref rest @ ..] => (rest, size + 8),
            [0x41, 0x54..=0x57, ref rest @ ..] => (rest, size + 8),
            [0x48, 0x83, 0xEC, n, ref rest @ ..] => (rest, size + usize::from(n)),
            [0x48, 0x81, 0xEC, a, b, c, d, ref rest @ ..] => {
                (rest, size + u32::from_le_bytes([a, b, c, d]) as usize)
            }
            _ => break,
        };
    }
    returned(stack, at.stack + size)
}

/// The caller of a C builtin (which has no frame of ours): its return address
/// is the first code address on the stack.
pub fn from_c(stack: &Stack, at: At) -> Option<At> {
    (0..64).map(|k| at.stack + 8 * k).find_map(|place| {
        module_at(stack.read(place)?.wrapping_sub(1))?;
        returned(stack, place)
    })
}

// ---------------------------------------------------------------------------
// Hardware trap inspection
// ---------------------------------------------------------------------------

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

//! `memcpy` and `memmove` of a runtime that is linked with musl, for x86-64.
//!
//! musl's move a word at a time with `rep movsq`, which takes some thirty
//! cycles to begin, and single bytes before and after. Most copies of the host
//! are of a few words, so a program that echoes lines spent a quarter of its
//! time there. These are two moves that overlap for up to 32 bytes and four for
//! up to 64, as in glibc's `memmove-vec-unaligned-erms.S`, with the vectors
//! that each x86-64 processor has. For ARM64 musl has ARM's own.
//! `tests/unit/static_copy.rs` has them under names of Rust's.
#![allow(unsafe_code)]

use std::arch::naked_asm;
use std::ffi::c_void;

/// C's `memcpy`, whose ranges may overlap here too.
///
/// # Safety
/// As C's.
#[cfg_attr(target_env = "musl", unsafe(no_mangle))]
#[unsafe(naked)]
pub unsafe extern "C" fn memcpy(
    to: *mut c_void,
    from: *const c_void,
    length: usize,
) -> *mut c_void {
    naked_asm!("jmp {}", sym memmove)
}

/// C's `memmove`.
///
/// # Safety
/// As C's.
#[cfg_attr(target_env = "musl", unsafe(no_mangle))]
#[unsafe(naked)]
pub unsafe extern "C" fn memmove(
    to: *mut c_void,
    from: *const c_void,
    length: usize,
) -> *mut c_void {
    // Each part loads all that its stores could cover before it stores.
    naked_asm!(
        "mov rax, rdi",
        "cmp rdx, 16",
        "jb 20f",
        "cmp rdx, 32",
        "ja 30f",
        // 16 to 32 bytes.
        "movups xmm0, [rsi]",
        "movups xmm1, [rsi + rdx - 16]",
        "movups [rdi], xmm0",
        "movups [rdi + rdx - 16], xmm1",
        "ret",
        "20:",
        "cmp edx, 8",
        "jb 21f",
        // 8 to 15 bytes.
        "mov rcx, [rsi]",
        "mov r8, [rsi + rdx - 8]",
        "mov [rdi], rcx",
        "mov [rdi + rdx - 8], r8",
        "ret",
        "21:",
        "cmp edx, 4",
        "jb 22f",
        // 4 to 7 bytes.
        "mov ecx, [rsi]",
        "mov r8d, [rsi + rdx - 4]",
        "mov [rdi], ecx",
        "mov [rdi + rdx - 4], r8d",
        "ret",
        "22:",
        "test edx, edx",
        "je 23f",
        // 1 to 3 bytes: the first, the middle and the last one.
        "movzx ecx, byte ptr [rsi]",
        "movzx r8d, byte ptr [rsi + rdx - 1]",
        "mov r9, rdx",
        "shr r9, 1",
        "movzx r10d, byte ptr [rsi + r9]",
        "mov [rdi], cl",
        "mov [rdi + r9], r10b",
        "mov [rdi + rdx - 1], r8b",
        "23:",
        "ret",
        "30:",
        "cmp rdx, 64",
        "ja 40f",
        // 33 to 64 bytes.
        "movups xmm0, [rsi]",
        "movups xmm1, [rsi + 16]",
        "movups xmm2, [rsi + rdx - 32]",
        "movups xmm3, [rsi + rdx - 16]",
        "movups [rdi], xmm0",
        "movups [rdi + 16], xmm1",
        "movups [rdi + rdx - 32], xmm2",
        "movups [rdi + rdx - 16], xmm3",
        "ret",
        "40:",
        // Backward if it ends up inside of what it comes from.
        "mov rcx, rdi",
        "sub rcx, rsi",
        "cmp rcx, rdx",
        "jb 60f",
        "cmp rdx, 2048",
        "jae 50f",
        "movups xmm2, [rsi + rdx - 32]",
        "movups xmm3, [rsi + rdx - 16]",
        "lea r8, [rdi + rdx - 32]",
        "41:",
        "movups xmm0, [rsi]",
        "movups xmm1, [rsi + 16]",
        "movups [rdi], xmm0",
        "movups [rdi + 16], xmm1",
        "add rsi, 32",
        "add rdi, 32",
        "cmp rdi, r8",
        "jb 41b",
        "movups [r8], xmm2",
        "movups [r8 + 16], xmm3",
        "ret",
        "50:",
        // Long: the processor's own copy, to an address that is a multiple of
        // 16. The first and the last bytes are stored after it.
        "movups xmm0, [rsi]",
        "mov r8, [rsi + rdx - 8]",
        "lea r9, [rdi + rdx - 8]",
        "lea rdi, [rdi + 16]",
        "and rdi, -16",
        "mov rcx, rdi",
        "sub rcx, rax",
        "add rsi, rcx",
        "sub rdx, rcx",
        "mov rcx, rdx",
        "shr rcx, 3",
        "rep movsq",
        "mov [r9], r8",
        "movups [rax], xmm0",
        "ret",
        "60:",
        "movups xmm2, [rsi]",
        "movups xmm3, [rsi + 16]",
        "61:",
        "movups xmm0, [rsi + rdx - 16]",
        "movups xmm1, [rsi + rdx - 32]",
        "movups [rdi + rdx - 16], xmm0",
        "movups [rdi + rdx - 32], xmm1",
        "sub rdx, 32",
        "cmp rdx, 32",
        "ja 61b",
        "movups [rdi], xmm2",
        "movups [rdi + 16], xmm3",
        "ret",
    )
}

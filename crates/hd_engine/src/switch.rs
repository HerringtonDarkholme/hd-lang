//! The way between the host's stack and the one that compiled code runs on.
//!
//! Compiled code runs on a stack of its own (`stack.rs`). Its host calls do
//! not run there: the code leaves, as if the call that entered it returned,
//! with the function to call, and the host enters it again with the answer.
//! So a host function that waits is one that has not answered yet, and an
//! instance can wait on no thread at all; a trap is a way to leave too.
//!
//! Prior art: Wasmtime's stack switching proposal and its fibers switch the
//! same registers. Lua's `lua_yieldk` leaves C the same way.
#![allow(unsafe_code)]

use std::arch::naked_asm;

/// What compiled code and its host tell each other. Compiled code finds it by
/// `layout::ACTIVATION`, and the signal handler by [`crate::signal`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Activation {
    /// The host's stack pointer while code runs, and the code's while the
    /// host does.
    pub host: usize,
    pub code: usize,
    /// The number and the buffer of the host function to call.
    pub number: u64,
    pub buffer: *mut u128,
    /// The addresses of the stack that code runs on, guard included.
    pub low: usize,
    pub high: usize,
    /// Where a trap was: its code, and the registers that lead to its frames.
    pub trap: u64,
    pub pc: usize,
    pub frame: usize,
    pub stack: usize,
}

/// How compiled code left.
pub const RETURNED: u32 = 0;
pub const CALLS: u32 = 1;
pub const TRAPPED: u32 = 2;

macro_rules! leave {
    ($status:literal) => {
        concat!(
            "mov rsp, [rdi]\n",
            "mov eax, ", $status, "\n",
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
        // The frame that ends every walk.
        "xor ebp, ebp",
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

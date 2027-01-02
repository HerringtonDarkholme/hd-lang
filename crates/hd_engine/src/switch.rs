//! The way between the host's stack and the one that compiled code runs on.
//!
//! Compiled code runs on a stack of its own. Its host calls do not run there:
//! the code leaves, as if the call that entered it returned, with the function
//! to call, and the host enters it again with the answer. So a host function
//! that waits is one that has not answered yet, and an instance can wait on no
//! thread at all; a trap is a way to leave too.
//!
//! All of it is one switch of stacks, `crate::arch::switch`: it saves what a call
//! keeps and the stack pointer, takes another stack pointer, and restores what was
//! saved there. Code that never ran has a stack that looks as if it had left
//! (`first`), and code that traps saves nothing (`switch_to`).
//!
//! Prior art: Boost.Context's `jump_fcontext` and `make_fcontext`, which also keep
//! the limits of the stack in Windows's thread block beside the registers.
//! Lua's `lua_yieldk` leaves C the same way.
#![allow(unsafe_code)]

pub use crate::arch::{call_host, call_host_native, switch_to};
use crate::arch::{first, switch};
use crate::os::Running;

/// What compiled code and its host tell each other. Compiled code finds it by
/// `layout::ACTIVATION` (or `vmctx::ACTIVATION` in native-pointer mode), and
/// `os/trap.c` has its own declaration of it.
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
    /// Why code trapped, if it did.
    pub fault: Fault,
}

/// What the system said of a fault.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Fault {
    /// One of `crate::trap`'s kinds.
    pub kind: u64,
    /// What the code accessed, for a fault of memory.
    pub address: usize,
    /// The instruction, and the stack pointer.
    pub pc: usize,
    pub stack: usize,
    /// The general registers by their numbers in instructions: 16 of x86-64's, 31
    /// of ARM64's.
    pub registers: [usize; 31],
}

// What the assembly of `crate::arch` and `os/trap.c` have as numbers.
const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(Activation, host) == 0);
    assert!(offset_of!(Activation, code) == 8);
    assert!(offset_of!(Activation, number) == 16);
    assert!(offset_of!(Activation, buffer) == 24);
    assert!(offset_of!(Activation, low) == 32);
    assert!(offset_of!(Activation, high) == 40);
    assert!(offset_of!(Activation, fault) == 48);
    assert!(size_of::<Fault>() == 35 * 8);
};

impl Activation {
    /// That of a store whose code has not run.
    pub const NEW: Activation = Activation {
        host: 0,
        code: 0,
        number: 0,
        buffer: std::ptr::null_mut(),
        low: 0,
        high: 0,
        fault: Fault {
            kind: 0,
            address: 0,
            pc: 0,
            stack: 0,
            registers: [0; 31],
        },
    };
}

/// How compiled code left: it has returned, or calls the host. `os/trap.c` has the
/// third, 2, of code that trapped.
pub const RETURNED: u32 = 0;
pub const CALLS: u32 = 1;

/// Runs `entry(callee, buffer)` on the stack that ends at `stack`, a multiple of
/// 16, for the memory or the [`crate::VmCtx`] at `context`, and says how it left.
///
/// Part of its caller, as [`resume`] is.
///
/// # Safety
/// `entry` is of `callee`'s type, and all of it is of one live instance.
#[expect(clippy::inline_always, reason = "its return is not predicted")]
#[inline(always)]
pub unsafe fn enter(
    activation: *mut Activation,
    stack: usize,
    entry: *const u8,
    callee: *const u8,
    buffer: *mut u128,
    context: *mut u8,
) -> u32 {
    let words = [
        entry as usize,
        callee as usize,
        buffer as usize,
        context as usize,
    ];
    // SAFETY: the stack is the activation's, and nothing uses it below `stack`.
    unsafe {
        (*activation).code = first(activation, stack, words);
        resume(activation)
    }
}

/// Goes on with the code that left to call the host, which has answered.
///
/// It is part of its caller: the processor has no address of this return left, as the
/// switch back is a jump, and would take the caller's for it.
///
/// # Safety
/// `activation` is of such code.
#[expect(clippy::inline_always, reason = "its return is not predicted")]
#[inline(always)]
pub unsafe fn resume(activation: *mut Activation) -> u32 {
    let _running = Running::new(activation);
    // SAFETY: the code left by a switch that wrote `code`, or `first` did.
    unsafe { switch(&raw mut (*activation).host, (*activation).code, 0) }
}

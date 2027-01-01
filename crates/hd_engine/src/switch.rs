//! The way between the host's stack and the one that compiled code runs on.
//!
//! Compiled code runs on a stack of its own. Its host calls do not run there:
//! the code leaves, as if the call that entered it returned, with the function
//! to call, and the host enters it again with the answer. So a host function
//! that waits is one that has not answered yet, and an instance can wait on no
//! thread at all; a trap is a way to leave too.
//!
//! The architecture-specific stack-switching stubs live in `crate::arch`.
//!
//! Prior art: Wasmtime's stack switching proposal and its fibers switch the
//! same registers. Lua's `lua_yieldk` leaves C the same way.

pub use crate::arch::{call_host, call_host_native, enter, leave_trapped, resume};

/// What compiled code and its host tell each other. Compiled code finds it by
/// `layout::ACTIVATION` (or `vmctx::ACTIVATION` in native-pointer mode), and
/// the OS trap handler by `crate::os`.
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
    /// Where a trap was: its code, instruction pointer, stack pointer, and
    /// architecture-specific unwind registers (`x29`/`x30` on ARM64, `rbp` on
    /// Windows x86-64).
    pub trap: u64,
    pub pc: usize,
    pub stack: usize,
    pub fp: usize,
    pub lr: usize,
    /// Saved host stack limits (used on Windows TIB; zero elsewhere).
    pub host_stack_base: usize,
    pub host_stack_limit: usize,
    pub host_dealloc_stack: usize,
    /// Active module's code range and sorted trap-table rows for lock-free,
    /// async-signal-safe PC-indexed trap decoding on x86-64 `SIGILL` /
    /// `EXCEPTION_ILLEGAL_INSTRUCTION`.
    pub code_base: usize,
    pub code_len: usize,
    pub traps_ptr: *const [[u8; 4]; 2],
    pub traps_len: usize,
    /// Non-zero when the active instance runs in native-pointer (`VmCtx`) mode
    /// with no `BELOW = 2 GiB` linear-memory guard region.
    pub native_mem: u8,
}

/// How compiled code left.
pub const RETURNED: u32 = 0;
pub const CALLS: u32 = 1;

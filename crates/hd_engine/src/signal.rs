//! Traps that the machine finds: an access of unmapped memory, a division by
//! zero, `ud2`. The handler notes the trap in the thread's activation and
//! sends the thread to where code leaves (`switch.rs`).
//!
//! Prior art: Wasmtime's `runtime/vm/sys/unix/signals.rs` handles the same
//! signals, and passes on the ones that are not its own as this does.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::sync::OnceLock;

use crate::Trap;
use crate::layout::TRAPS;
use crate::switch::{Activation, leave_trapped};

thread_local! {
    /// The activation whose code this thread runs, or null.
    static RUNNING: Cell<*mut Activation> = const { Cell::new(std::ptr::null_mut()) };
    static STACK: SignalStack = SignalStack::new();
}

/// The bytes of the stack that a handler runs on: code's own may be full.
const STACK_SIZE: usize = 64 << 10;

/// The thread's signal stack, unless it has one as large.
struct SignalStack(Option<*mut libc::c_void>);

impl SignalStack {
    fn new() -> SignalStack {
        // SAFETY: the calls get valid pointers, and the stack stays mapped
        // until the thread ends (`drop`).
        unsafe {
            let mut old: libc::stack_t = std::mem::zeroed();
            libc::sigaltstack(std::ptr::null(), &raw mut old);
            if old.ss_flags & libc::SS_DISABLE == 0 && old.ss_size >= STACK_SIZE {
                return SignalStack(None);
            }
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let access = libc::PROT_READ | libc::PROT_WRITE;
            let stack = libc::mmap(std::ptr::null_mut(), STACK_SIZE, access, flags, -1, 0);
            if stack == libc::MAP_FAILED {
                return SignalStack(None);
            }
            let new = libc::stack_t {
                ss_sp: stack,
                ss_flags: 0,
                ss_size: STACK_SIZE,
            };
            libc::sigaltstack(&raw const new, std::ptr::null_mut());
            SignalStack(Some(stack))
        }
    }
}

impl Drop for SignalStack {
    fn drop(&mut self) {
        if let Some(stack) = self.0 {
            // SAFETY: nothing runs on the stack, which this made.
            unsafe {
                let mut off: libc::stack_t = std::mem::zeroed();
                off.ss_flags = libc::SS_DISABLE;
                off.ss_size = STACK_SIZE;
                libc::sigaltstack(&raw const off, std::ptr::null_mut());
                libc::munmap(stack, STACK_SIZE);
            }
        }
    }
}

const SIGNALS: [libc::c_int; 4] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE];

/// What handled each signal before.
static BEFORE: OnceLock<[libc::sigaction; 4]> = OnceLock::new();

/// Prepares the thread to run compiled code.
pub fn prepare() {
    BEFORE.get_or_init(|| {
        SIGNALS.map(|signal| {
            // SAFETY: the handler keeps to what one may do in one. Each
            // structure is valid when zero.
            unsafe {
                let mut new: libc::sigaction = std::mem::zeroed();
                let mut old: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = handle as *const () as usize;
                new.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
                libc::sigemptyset(&raw mut new.sa_mask);
                libc::sigaction(signal, &raw const new, &raw mut old);
                old
            }
        })
    });
    STACK.with(|_| ());
}

/// Says that this thread runs the code of `activation` until the result goes.
pub struct Running(*mut Activation);

impl Running {
    pub fn new(activation: *mut Activation) -> Running {
        Running(RUNNING.replace(activation))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.set(self.0);
    }
}

unsafe extern "C" fn handle(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    let activation = RUNNING.get();
    // SAFETY: the kernel gives both, and a running activation is live. Only
    // this thread uses it.
    unsafe {
        let registers = &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs;
        let of = |register: libc::c_int| {
            registers[register.cast_unsigned() as usize].cast_unsigned() as usize
        };
        let stack = of(libc::REG_RSP);
        if !activation.is_null() && (*activation).low <= stack && stack <= (*activation).high {
            let activation = &mut *activation;
            let trap = match signal {
                libc::SIGILL => Trap::UnreachableCodeReached as u64,
                libc::SIGFPE if divides_by_zero(registers) => Trap::IntegerDivisionByZero as u64,
                libc::SIGFPE => Trap::IntegerOverflow as u64,
                _ => fault((*info).si_addr() as usize, of(libc::REG_R15), activation),
            };
            activation.trap = trap;
            activation.pc = of(libc::REG_RIP);
            activation.frame = of(libc::REG_RBP);
            activation.stack = stack;
            registers[libc::REG_RDI as usize] = std::ptr::from_mut(activation) as i64;
            registers[libc::REG_RIP as usize] = leave_trapped as *const () as i64;
            return;
        }
        pass_on(signal, info, context);
    }
}

/// The trap of an access at `address`, for code with the memory at `heap`.
fn fault(address: usize, heap: usize, activation: &Activation) -> u64 {
    let from = address.wrapping_sub(heap).cast_signed() as i64 - TRAPS;
    if (0..256 * 16).contains(&from) {
        return from.cast_unsigned() / 16;
    }
    if activation.low <= address && address < activation.high {
        return Trap::StackOverflow as u64;
    }
    Trap::MemoryOutOfBounds as u64
}

/// Whether the divisor of the division at the instruction pointer is zero:
/// the other reason for the signal is a quotient that is too large.
///
/// # Safety
/// `registers` are of a thread that a division stopped.
unsafe fn divides_by_zero(registers: &[libc::greg_t; 23]) -> bool {
    /// The registers in the order of their numbers in an instruction.
    const ORDER: [libc::c_int; 16] = [
        libc::REG_RAX,
        libc::REG_RCX,
        libc::REG_RDX,
        libc::REG_RBX,
        libc::REG_RSP,
        libc::REG_RBP,
        libc::REG_RSI,
        libc::REG_RDI,
        libc::REG_R8,
        libc::REG_R9,
        libc::REG_R10,
        libc::REG_R11,
        libc::REG_R12,
        libc::REG_R13,
        libc::REG_R14,
        libc::REG_R15,
    ];
    let of = |number: u8| registers[ORDER[usize::from(number)].cast_unsigned() as usize];
    let mut at = registers[libc::REG_RIP as usize] as *const u8;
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
            of(base | (rex & 1) << 3)
        } else {
            let mut address = 0;
            let mut based = true;
            if base == 4 {
                let scaled = next();
                let index = scaled >> 3 & 7 | (rex & 2) << 2;
                if index != 4 {
                    address += of(index) << (scaled >> 6);
                }
                based = scaled & 7 != 5 || mode >> 6 != 0;
                if based {
                    address += of(scaled & 7 | (rex & 1) << 3);
                }
            } else {
                address += of(base | (rex & 1) << 3);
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

/// Gives a signal that is not of compiled code to whoever had it before.
///
/// # Safety
/// The arguments are a handler's own.
unsafe fn pass_on(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let Some(at) = SIGNALS.iter().position(|s| *s == signal) else {
        return;
    };
    let Some(before) = BEFORE.get().map(|before| &before[at]) else {
        return;
    };
    // SAFETY: what was installed is a handler of the kind its flags say, or
    // the default, which the instruction meets when it runs again.
    unsafe {
        match before.sa_sigaction {
            libc::SIG_DFL | libc::SIG_IGN => {
                libc::sigaction(signal, before, std::ptr::null_mut());
            }
            old if before.sa_flags & libc::SA_SIGINFO != 0 => {
                let old: unsafe extern "C" fn(
                    libc::c_int,
                    *mut libc::siginfo_t,
                    *mut libc::c_void,
                ) = std::mem::transmute(old);
                old(signal, info, context);
            }
            old => {
                let old: unsafe extern "C" fn(libc::c_int) = std::mem::transmute(old);
                old(signal);
            }
        }
    }
}

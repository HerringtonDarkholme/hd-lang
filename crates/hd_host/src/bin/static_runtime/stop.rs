//! What the static runtime says when its own Rust panics.
//!
//! `scripts/static-runtime.sh` builds it with a panic that is one illegal instruction:
//! the texts, the code that formats them and the one that names the frames of Rust were a
//! third of the runtime, and only a bug in hd reaches them. This gives such a bug a
//! message with the place of that instruction, which `addr2line` names in a build with
//! symbols, and the exit status of an internal error. A panic or a trap of the program
//! itself does not come here.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::null_mut;

/// A panic of Rust: `ud2` on x86-64 and `brk` on ARM64.
#[cfg(target_arch = "x86_64")]
const PANIC: libc::c_int = libc::SIGILL;
#[cfg(target_arch = "aarch64")]
const PANIC: libc::c_int = libc::SIGTRAP;

const TEXT: &[u8] = b"internal error: a bug in hd stopped the program at runtime+0x";

/// Of an address.
const DIGITS: usize = 16;

unsafe extern "C" {
    /// The start of this executable, by the linker.
    static __ehdr_start: u8;
}

/// Prepares it. The engine's own handler, which comes later, gives what is not of the
/// program's code to this one.
pub fn prepare() {
    // SAFETY: a structure of zeros is valid, and so are the pointers.
    unsafe {
        let mut new: libc::sigaction = std::mem::zeroed();
        new.sa_sigaction = stopped as *const () as usize;
        new.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigaction(PANIC, &raw const new, null_mut());
    }
}

extern "C" fn stopped(_signal: libc::c_int, _info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: the kernel gives a handler of this kind the context of what it stopped.
    let machine = unsafe { &(*context.cast::<libc::ucontext_t>()).uc_mcontext };
    #[cfg(target_arch = "x86_64")]
    let at = machine.gregs[libc::REG_RIP as usize].cast_unsigned();
    #[cfg(target_arch = "aarch64")]
    let at = machine.pc;
    let at = at.wrapping_sub((&raw const __ehdr_start).addr() as u64);
    let mut line = [b'\n'; TEXT.len() + DIGITS + 1];
    line[..TEXT.len()].copy_from_slice(TEXT);
    for (place, digit) in line[TEXT.len()..].iter_mut().zip((0..DIGITS).rev()) {
        *place = b"0123456789abcdef"[(at >> (4 * digit) & 15) as usize];
    }
    // SAFETY: a handler may make both calls, and the bytes are there.
    unsafe {
        libc::write(2, line.as_ptr().cast(), line.len());
        libc::_exit(101);
    }
}

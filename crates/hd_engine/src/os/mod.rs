//! OS-specific runtime primitives: page size, virtual memory mappings, shared
//! memory backing, futex wait/wake, and hardware trap handling. Every other
//! module in `hd_engine` is OS-neutral.
#![allow(unsafe_code)]

use crate::Trap;
use crate::layout::TRAPS;
use crate::switch::Activation;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

/// Memory protection modes for [`Map::protect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protect {
    ReadWrite,
    ReadExec,
}

/// The trap of a memory fault at `address`, for code whose memory starts at
/// `heap`.
pub(crate) fn fault(address: usize, heap: usize, activation: &Activation) -> u64 {
    let from = address.wrapping_sub(heap).cast_signed() as i64 - TRAPS;
    if (0..256 * 16).contains(&from) {
        return from.cast_unsigned() / 16;
    }
    if activation.low <= address && address < activation.high {
        return Trap::StackOverflow as u64;
    }
    Trap::MemoryOutOfBounds as u64
}

/// Address of C's `memmove`, called by compiled code on its own stack.
pub fn copy_fn() -> u64 {
    libc::memmove as *const () as u64
}

/// Address of C's `memset`, called by compiled code on its own stack.
pub fn fill_fn() -> u64 {
    libc::memset as *const () as u64
}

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

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

/// Memory protection modes for [`Map::protect`].
#[allow(
    dead_code,
    reason = "ReadWrite is used on Unix; Windows commits via VirtualAlloc"
)]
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

/// Address of the bulk memory copy helper called by compiled code.
pub fn copy_fn() -> u64 {
    crate::arch::copy_fn()
}

/// Address of the bulk memory fill helper called by compiled code.
pub fn fill_fn() -> u64 {
    crate::arch::fill_fn()
}

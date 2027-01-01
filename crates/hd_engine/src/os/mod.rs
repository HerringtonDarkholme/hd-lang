//! OS-specific runtime primitives: page size, aligned virtual-memory
//! allocation (`os_alloc`/`os_free`), direct process-address futex wait/wake
//! (`os_wait_u32`/`os_notify`), virtual memory mappings, shared memory
//! backing, and hardware trap handling. Every other module in `hd_engine` is
//! OS-neutral.
#![allow(unsafe_code)]

use std::sync::atomic::AtomicU32;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hd_base::HashMap;

use crate::layout::TRAPS;
use crate::memory::WaitResult;
use crate::switch::Activation;
use crate::{Result, Trap};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

pub(crate) use platform::{
    Map, Running, SharedBacking, futex_wait, futex_wake, prepare_stack, prepare_traps,
    reset_stack_guard,
};
pub use platform::{os_alloc, os_free, page_size};

/// Memory protection modes for [`Map::protect`].
#[allow(
    dead_code,
    reason = "ReadWrite is used on Unix; Windows commits via VirtualAlloc"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protect {
    ReadOnly,
    ReadWrite,
    ReadExec,
}

/// Validates arguments for [`os_alloc`]: `bytes` must be a non-zero multiple
/// of the OS page size fitting in `isize`, and `align` must be a power of two
/// at least as large as the OS page size.
pub(crate) fn valid_os_alloc_args(bytes: usize, align: usize, page: usize) -> bool {
    bytes != 0
        && bytes.is_multiple_of(page)
        && isize::try_from(bytes).is_ok()
        && align.is_power_of_two()
        && align >= page
}

/// Waits while `*addr == expected`, for at most `timeout`, on any
/// 4-byte-aligned process [`AtomicU32`] address (no `SharedMemory` required).
///
/// Returns [`Trap::NullReference`] if `addr` is null or
/// [`Trap::HeapMisaligned`] if `addr` is not 4-byte aligned.
///
/// # Safety
/// When non-null and 4-byte aligned, `addr` must point to a live, readable
/// [`AtomicU32`] for the entire duration of the wait.
pub unsafe fn os_wait_u32(
    addr: *const AtomicU32,
    expected: u32,
    timeout: Option<Duration>,
) -> Result<WaitResult> {
    if addr.is_null() {
        return Err(Trap::NullReference.into());
    }
    if !(addr as usize).is_multiple_of(align_of::<AtomicU32>()) {
        return Err(Trap::HeapMisaligned.into());
    }
    // SAFETY: `addr` is non-null, 4-byte aligned, and guaranteed live by caller.
    let word = unsafe { &*addr };
    futex_wait(word, expected, timeout)
}

/// Wakes up to `count` threads waiting on `addr` via [`os_wait_u32`],
/// returning how many waiters were woken.
///
/// Returns [`Trap::NullReference`] if `addr` is null or
/// [`Trap::HeapMisaligned`] if `addr` is not 4-byte aligned.
///
/// # Safety
/// When non-null and 4-byte aligned, `addr` must point to a live [`AtomicU32`].
pub unsafe fn os_notify(addr: *const AtomicU32, count: u32) -> Result<u32> {
    if addr.is_null() {
        return Err(Trap::NullReference.into());
    }
    if !(addr as usize).is_multiple_of(align_of::<AtomicU32>()) {
        return Err(Trap::HeapMisaligned.into());
    }
    // SAFETY: `addr` is non-null, 4-byte aligned, and guaranteed live by caller.
    let word = unsafe { &*addr };
    futex_wake(word, count)
}

/// The trap of a memory fault at `address`, for code whose memory/context
/// register holds `heap`.
pub(crate) fn fault(address: usize, heap: usize, activation: &Activation) -> u64 {
    if activation.native_mem == 0 {
        let from = address.wrapping_sub(heap).cast_signed() as i64 - TRAPS;
        if (0..256 * 16).contains(&from) {
            return from.cast_unsigned() / 16;
        }
    }
    if activation.low <= address && address < activation.high {
        return Trap::StackOverflow as u64;
    }
    Trap::MemoryOutOfBounds as u64
}

/// The segments that a program has from the system, by address. They go with the
/// last store of it, as a Wasm memory does: a session or a run of tests starts
/// many programs in one process.
///
/// Cost: one lookup for each system call that takes or gives a segment.
#[derive(Default)]
pub(crate) struct Segments(Mutex<HashMap<usize, usize>>);

impl Segments {
    /// As [`os_alloc`].
    pub fn take(&self, bytes: usize, align: usize) -> *mut u8 {
        let first = os_alloc(bytes, align);
        if !first.is_null() {
            self.all().insert(first as usize, bytes);
        }
        first
    }

    /// As [`os_free`], for a segment of this program.
    ///
    /// # Safety
    /// As for that.
    pub unsafe fn give(&self, first: *mut u8, bytes: usize) {
        // Before its address is free for another thread's.
        self.all().remove(&(first as usize));
        // SAFETY: the caller's promise.
        unsafe { os_free(first, bytes) };
    }

    fn all(&self) -> MutexGuard<'_, HashMap<usize, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Segments {
    fn drop(&mut self) {
        for (&first, &bytes) in &*self.all() {
            // SAFETY: what runs code of the program is gone.
            unsafe { os_free(first as *mut u8, bytes) };
        }
    }
}

/// Address of the bulk memory copy helper called by compiled code.
pub(crate) fn copy_fn() -> u64 {
    crate::arch::copy_fn()
}

/// Address of the bulk memory fill helper called by compiled code.
pub(crate) fn fill_fn() -> u64 {
    crate::arch::fill_fn()
}

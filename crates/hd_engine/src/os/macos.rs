//! macOS implementation of OS primitives: `MAP_JIT` with W^X toggle
//! (`pthread_jit_write_protect_np`), and waits on an address.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;

use super::Protect;
use crate::switch::Activation;
use crate::{Error, Result};

/// The host's memory protection granularity, queried once (16 KiB on Apple Silicon).
pub fn page_size() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    *PAGE.get_or_init(|| {
        // SAFETY: `sysconf(_SC_PAGESIZE)` has no preconditions.
        let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(n).unwrap_or(16384).max(4096)
    })
}

unsafe extern "C" {
    fn pthread_jit_write_protect_np(enabled: libc::c_int);
}

/// The address of the function `name` of the libraries that the process has.
pub fn symbol(name: &std::ffi::CStr) -> Option<usize> {
    // SAFETY: `name` ends in a zero, and a lookup runs no code of a library.
    let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!address.is_null()).then_some(address as usize)
}

// ---------------------------------------------------------------------------
// Virtual memory mappings
// ---------------------------------------------------------------------------

/// Address space that this process reserves, and frees when it goes.
pub struct Map {
    first: *mut u8,
    length: usize,
    jit: bool,
}

// SAFETY: the address space belongs to the process, not to a thread.
unsafe impl Send for Map {}
// SAFETY: as above; who writes to it is its users' concern.
unsafe impl Sync for Map {}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        let length = length.next_multiple_of(page_size());
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
        // SAFETY: a new mapping at a free place.
        let first = unsafe { libc::mmap(null_mut(), length, libc::PROT_NONE, flags, -1, 0) };
        if first == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Map {
            first: first.cast(),
            length,
            jit: false,
        })
    }

    pub fn first(&self) -> *mut u8 {
        self.first
    }

    pub fn length(&self) -> usize {
        self.length
    }

    /// Lets reads and writes touch the pages that hold `length` bytes at `from`.
    pub fn open(&self, from: usize, length: usize) -> Result<()> {
        self.protect(from, length, Protect::ReadWrite)
    }

    pub fn protect(&self, from: usize, length: usize, how: Protect) -> Result<()> {
        let page = page_size();
        let start = from / page * page;
        let end = (from + length).next_multiple_of(page);
        assert!(end <= self.length, "a range past the mapping");
        if start == end || self.jit {
            return Ok(());
        }
        let flags = match how {
            Protect::ReadOnly => libc::PROT_READ,
            Protect::ReadWrite => libc::PROT_READ | libc::PROT_WRITE,
            Protect::ReadExec => libc::PROT_READ | libc::PROT_EXEC,
        };
        // SAFETY: the pages are of this mapping.
        if unsafe { libc::mprotect(self.first.add(start).cast(), end - start, flags) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// Maps `bytes` into a fresh `MAP_JIT` mapping ready to be made executable.
    pub fn from_bytes(bytes: &[u8]) -> Result<Map> {
        let length = bytes.len().max(1).next_multiple_of(page_size());
        let prot = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT;
        // SAFETY: a new MAP_JIT mapping at a free place.
        let first = unsafe { libc::mmap(null_mut(), length, prot, flags, -1, 0) };
        if first == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        let map = Map {
            first: first.cast(),
            length,
            jit: true,
        };
        // SAFETY: disable thread W^X write-protect solely for the copy into this
        // fresh MAP_JIT region, then re-enable immediately.
        unsafe {
            pthread_jit_write_protect_np(0);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), map.first, bytes.len());
            pthread_jit_write_protect_np(1);
        }
        Ok(map)
    }

    /// Makes `[from..from + length]` executable. Only code that this process
    /// wrote needs its instruction cache flushed: flushing a file's pages would
    /// read all of them.
    pub fn make_executable(&self, from: usize, length: usize) -> Result<()> {
        if !self.jit {
            return self.protect(from, length, Protect::ReadExec);
        }
        // SAFETY: range is within the mapping.
        unsafe { crate::arch::flush_icache(self.first.add(from), length) };
        Ok(())
    }

    /// `length` bytes of `file` starting at page-aligned `offset`, mapped
    /// read-only (later made executable in part).
    pub fn file_range(file: &File, offset: u64, length: usize) -> Result<Map> {
        if !offset.is_multiple_of(page_size() as u64) {
            return Err(Error::msg("image offset is not page-aligned"));
        }
        let off =
            libc::off_t::try_from(offset).map_err(|_| Error::msg("image offset exceeds off_t"))?;
        let flags = libc::MAP_PRIVATE;
        // SAFETY: a new mapping at a free place from a page-aligned offset.
        let first = unsafe {
            libc::mmap(
                null_mut(),
                length,
                libc::PROT_READ,
                flags,
                file.as_raw_fd(),
                off,
            )
        };
        if first == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Map {
            first: first.cast(),
            length: length.next_multiple_of(page_size()),
            jit: false,
        })
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: this made the mapping, and its users went before it.
        let _ = unsafe { libc::munmap(self.first.cast(), self.length) };
    }
}

/// Prepares a reserved stack mapping: opens the usable stack above the guard zone.
pub fn prepare_stack(map: &Map, guard: usize, size: usize) -> Result<()> {
    map.open(guard, size)
}

/// Re-arms the stack overflow guard after a stack-overflow trap (no-op on
/// macOS, where the guard zone stays `PROT_NONE`).
pub fn reset_stack_guard(_activation: &Activation) {}

// ---------------------------------------------------------------------------
// Futex wait / wake
// ---------------------------------------------------------------------------

// What libc++ and Apple's own libraries wait by. `os_sync_wait_on_address` is the
// same call, from macOS 14.4 on.
unsafe extern "C" {
    fn __ulock_wait(operation: u32, address: *const u32, value: u64, micros: u32) -> i32;
    fn __ulock_wake(operation: u32, address: *const u32, value: u64) -> i32;
}
const UL_COMPARE_AND_WAIT: u32 = 1;
const ULF_WAKE_ALL: u32 = 0x100;
const ULF_NO_ERRNO: u32 = 0x0100_0000;

/// Waits while `*word == expected`, or for less.
pub fn address_wait(word: &AtomicU32, expected: u32) {
    let operation = UL_COMPARE_AND_WAIT | ULF_NO_ERRNO;
    // SAFETY: `word` is live; no time is for ever.
    unsafe { __ulock_wait(operation, word.as_ptr(), expected.into(), 0) };
}

/// Wakes all that wait at `word`, which need not be there any more.
pub fn address_wake(word: *const AtomicU32) {
    let operation = UL_COMPARE_AND_WAIT | ULF_WAKE_ALL | ULF_NO_ERRNO;
    // SAFETY: the kernel only looks up the address.
    unsafe { __ulock_wake(operation, word.cast(), 0) };
}

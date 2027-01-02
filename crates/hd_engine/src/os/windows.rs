//! Windows implementation of OS primitives: `VirtualAlloc2` placeholders and
//! `WaitOnAddress`.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::AtomicU32;
use std::sync::{Mutex, OnceLock, PoisonError};

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE, MEM_RESERVE_PLACEHOLDER,
    PAGE_EXECUTE_READ, PAGE_GUARD, PAGE_NOACCESS, PAGE_PROTECTION_FLAGS, PAGE_READONLY,
    PAGE_READWRITE, VirtualAlloc, VirtualAlloc2, VirtualFree, VirtualProtect,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, INFINITE, WaitOnAddress, WakeByAddressAll,
};

use super::Protect;
use crate::switch::Activation;
use crate::{Error, Result};

/// The host's memory protection granularity, queried once (4 KiB on Windows x86-64).
pub fn page_size() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    *PAGE.get_or_init(|| {
        let mut info = SYSTEM_INFO::default();
        // SAFETY: `GetSystemInfo` writes a valid `SYSTEM_INFO`.
        unsafe { GetSystemInfo(&raw mut info) };
        (info.dwPageSize as usize).max(4096)
    })
}

/// The host's virtual address reservation granularity (64 KiB on Windows).
fn alloc_granularity() -> usize {
    static GRAN: OnceLock<usize> = OnceLock::new();
    *GRAN.get_or_init(|| {
        let mut info = SYSTEM_INFO::default();
        // SAFETY: `GetSystemInfo` writes a valid `SYSTEM_INFO`.
        unsafe { GetSystemInfo(&raw mut info) };
        (info.dwAllocationGranularity as usize).max(page_size())
    })
}

/// The address of the function `name` of the system's libraries: those of the
/// kernel, which every process has, and the one of the sockets.
pub fn symbol(name: &std::ffi::CStr) -> Option<usize> {
    const LIBRARIES: [&std::ffi::CStr; 3] = [c"kernelbase.dll", c"kernel32.dll", c"ws2_32.dll"];
    LIBRARIES.iter().find_map(|library| {
        // SAFETY: both names end in a zero. The library is found in the system's
        // directory alone, and stays.
        unsafe {
            let library = LoadLibraryExA(
                library.as_ptr().cast(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            (!library.is_null())
                .then(|| GetProcAddress(library, name.as_ptr().cast()))
                .flatten()
                .map(|function| function as usize)
        }
    })
}

// ---------------------------------------------------------------------------
// Virtual memory mappings (`VirtualAlloc2` placeholders + `MapViewOfFile3`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegionKind {
    Placeholder,
    Private,
}

struct Region {
    offset: usize,
    length: usize,
    kind: RegionKind,
}

/// Address space that this process reserves, and frees when it goes.
pub struct Map {
    first: *mut u8,
    length: usize,
    regions: Mutex<Vec<Region>>,
}

// SAFETY: the address space belongs to the process, not to a thread.
unsafe impl Send for Map {}
// SAFETY: as above; who writes to it is its users' concern.
unsafe impl Sync for Map {}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        let length = length.max(1).next_multiple_of(alloc_granularity());
        // SAFETY: reserves a fresh placeholder region owned by this `Map`.
        let first = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                null(),
                length,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                null_mut(),
                0,
            )
        };
        if first.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Map {
            first: first.cast(),
            length,
            regions: Mutex::new(vec![Region {
                offset: 0,
                length,
                kind: RegionKind::Placeholder,
            }]),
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
        let page = page_size();
        let start = from / page * page;
        let end = (from + length).next_multiple_of(page);
        assert!(end <= self.length, "a range past the mapping");
        if length == 0 || start == end {
            return Ok(());
        }
        self.commit_range(start, end)
    }

    fn commit_range(&self, start: usize, end: usize) -> Result<()> {
        let mut regions = self.regions.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle valid for this process.
        let proc = unsafe { GetCurrentProcess() };
        for region in &mut *regions {
            let r_end = region.offset + region.length;
            if r_end <= start || region.offset >= end {
                continue;
            }
            if region.kind == RegionKind::Placeholder {
                // SAFETY: `region` is a live placeholder owned by this `Map`.
                let ptr = unsafe {
                    VirtualAlloc2(
                        proc,
                        self.first.add(region.offset).cast_const().cast(),
                        region.length,
                        MEM_RESERVE | MEM_REPLACE_PLACEHOLDER,
                        PAGE_NOACCESS,
                        null_mut(),
                        0,
                    )
                };
                if ptr.is_null() {
                    return Err(io::Error::last_os_error().into());
                }
                region.kind = RegionKind::Private;
            }
            let c_start = start.max(region.offset);
            let c_end = end.min(r_end);
            // SAFETY: `[c_start..c_end)` is inside a live private region of this `Map`.
            let ptr = unsafe {
                VirtualAlloc(
                    self.first.add(c_start).cast_const().cast(),
                    c_end - c_start,
                    MEM_COMMIT,
                    PAGE_READWRITE,
                )
            };
            if ptr.is_null() {
                return Err(io::Error::last_os_error().into());
            }
        }
        Ok(())
    }

    pub fn protect(&self, from: usize, length: usize, how: Protect) -> Result<()> {
        let page = page_size();
        let start = from / page * page;
        let end = (from + length).next_multiple_of(page);
        assert!(end <= self.length, "a range past the mapping");
        if length == 0 || start == end {
            return Ok(());
        }
        let flags = match how {
            Protect::ReadOnly => PAGE_READONLY,
            Protect::ReadWrite => PAGE_READWRITE,
            Protect::ReadExec => PAGE_EXECUTE_READ,
        };
        let regions = self.regions.lock().unwrap_or_else(PoisonError::into_inner);
        for region in &*regions {
            let r_end = region.offset + region.length;
            if r_end <= start || region.offset >= end {
                continue;
            }
            let p_start = start.max(region.offset);
            let p_end = end.min(r_end);
            let mut old: PAGE_PROTECTION_FLAGS = 0;
            // SAFETY: `[p_start..p_end)` lies inside a single committed region of this `Map`.
            let ok = unsafe {
                VirtualProtect(
                    self.first.add(p_start).cast_const().cast(),
                    p_end - p_start,
                    flags,
                    &raw mut old,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        Ok(())
    }

    /// Maps `bytes` into a fresh mapping ready to be made executable.
    pub fn from_bytes(bytes: &[u8]) -> Result<Map> {
        let length = bytes.len().max(1).next_multiple_of(page_size());
        // SAFETY: allocates a fresh committed RW region owned by this `Map`.
        let first =
            unsafe { VirtualAlloc(null(), length, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if first.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let first: *mut u8 = first.cast();
        // SAFETY: `first` is freshly committed with at least `bytes.len()` bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), first, bytes.len()) };
        Ok(Map {
            first,
            length,
            regions: Mutex::new(vec![Region {
                offset: 0,
                length,
                kind: RegionKind::Private,
            }]),
        })
    }

    /// Makes `[from..from + length]` executable and flushes the instruction cache.
    pub fn make_executable(&self, from: usize, length: usize) -> Result<()> {
        if length == 0 {
            return Ok(());
        }
        self.protect(from, length, Protect::ReadExec)?;
        // SAFETY: `[from..from + length)` is within this mapping.
        unsafe {
            FlushInstructionCache(
                GetCurrentProcess(),
                self.first.add(from).cast_const().cast(),
                length,
            );
        }
        Ok(())
    }

    /// Reads `length` bytes of `file` starting at `offset` into a committed mapping.
    pub fn file_range(file: &File, offset: u64, length: usize) -> Result<Map> {
        let alloc_len = length.max(1).next_multiple_of(page_size());
        // SAFETY: allocates a fresh committed RW region owned by this `Map`.
        let first =
            unsafe { VirtualAlloc(null(), alloc_len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if first.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let map = Map {
            first: first.cast(),
            length: alloc_len,
            regions: Mutex::new(vec![Region {
                offset: 0,
                length: alloc_len,
                kind: RegionKind::Private,
            }]),
        };
        // SAFETY: `map.first` is uniquely owned and committed for `alloc_len >= length` bytes.
        let buf = unsafe { std::slice::from_raw_parts_mut(map.first, length) };
        let mut done = 0;
        while done < length {
            let n = file.seek_read(&mut buf[done..], offset + done as u64)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF reading module image",
                )
                .into());
            }
            done += n;
        }
        Ok(map)
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        let regions = self
            .regions
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for region in regions.drain(..) {
            // SAFETY: each region belongs to this `Map`.
            unsafe { VirtualFree(self.first.add(region.offset).cast(), 0, MEM_RELEASE) };
        }
    }
}

// ---------------------------------------------------------------------------
// Stack guard setup (`PAGE_GUARD` trigger page + 60 KiB VEH cushion)
// ---------------------------------------------------------------------------

/// Committed RW cushion below the `PAGE_GUARD` trigger page so Windows'
/// `KiUserExceptionDispatcher` can run our vectored exception handler on the
/// faulting stack without double-faulting.
const VEH_CUSHION: usize = 60 << 10;

/// Prepares a reserved stack mapping: commits a 60 KiB RW VEH cushion below a
/// 4 KiB `PAGE_READWRITE | PAGE_GUARD` trigger page at `guard - page`, plus
/// the usable stack above `guard`.
pub fn prepare_stack(map: &Map, guard: usize, size: usize) -> Result<()> {
    let page = page_size();
    let cushion = VEH_CUSHION.next_multiple_of(page);
    let commit_start = guard
        .checked_sub(cushion + page)
        .ok_or_else(|| Error::msg("stack guard zone is smaller than the VEH cushion"))?;
    map.open(commit_start, cushion + page + size)?;
    let trigger = guard - page;
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    // SAFETY: `[trigger..trigger + page)` was just committed above.
    let ok = unsafe {
        VirtualProtect(
            map.first().add(trigger).cast_const().cast(),
            page,
            PAGE_READWRITE | PAGE_GUARD,
            &raw mut old,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

/// Re-arms the one-shot `PAGE_GUARD` trigger page after a stack-overflow trap.
pub fn reset_stack_guard(activation: &Activation) {
    if activation.low == 0 {
        return;
    }
    let page = page_size();
    let trigger = activation.low + crate::store::GUARD - page;
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    // SAFETY: `trigger` is the committed trigger page of this activation's stack.
    unsafe {
        VirtualProtect(
            trigger as *const c_void,
            page,
            PAGE_READWRITE | PAGE_GUARD,
            &raw mut old,
        );
    }
}

// ---------------------------------------------------------------------------
// Futex wait / wake (`WaitOnAddress`)
// ---------------------------------------------------------------------------

/// Waits while `*word == expected`, or for less.
pub fn address_wait(word: &AtomicU32, expected: u32) {
    // SAFETY: both are live and have four bytes.
    unsafe {
        WaitOnAddress(
            word.as_ptr().cast_const().cast(),
            (&raw const expected).cast(),
            size_of::<u32>(),
            INFINITE,
        );
    }
}

/// Wakes all that wait at `word`, which need not be there any more.
pub fn address_wake(word: *const AtomicU32) {
    // SAFETY: the system only looks up the address.
    unsafe { WakeByAddressAll(word.cast()) };
}

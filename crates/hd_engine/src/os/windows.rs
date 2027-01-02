//! Windows implementation of OS primitives: `VirtualAlloc2` placeholders and
//! `MapViewOfFile3` mappings, `SEC_RESERVE` pagefile-backed shared memory,
//! `WaitOnAddress`/`WakeByAddressSingle` wait table for atomic wait/notify,
//! and Vectored Exception Handler (`AddVectoredExceptionHandler`) trap handling.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_TIMEOUT, EXCEPTION_ACCESS_VIOLATION, EXCEPTION_GUARD_PAGE,
    EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_INT_DIVIDE_BY_ZERO, EXCEPTION_INT_OVERFLOW,
    EXCEPTION_STACK_OVERFLOW, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS, FlushInstructionCache,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT,
    MEM_EXTENDED_PARAMETER, MEM_EXTENDED_PARAMETER_0, MEM_EXTENDED_PARAMETER_1,
    MEM_PRESERVE_PLACEHOLDER, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
    MEM_RESERVE_PLACEHOLDER, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, MapViewOfFile3,
    MemExtendedParameterAddressRequirements, PAGE_EXECUTE_READ, PAGE_GUARD, PAGE_NOACCESS,
    PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE, SEC_RESERVE, UnmapViewOfFile,
    VirtualAlloc, VirtualAlloc2, VirtualFree, VirtualProtect,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, INFINITE, WaitOnAddress, WakeByAddressAll, WakeByAddressSingle,
};

use super::{HEAP_START, Protect, fault};
use crate::memory::WaitResult;
use crate::switch::{Activation, leave_trapped};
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
    View,
}

struct Region {
    offset: usize,
    length: usize,
    kind: RegionKind,
    /// If this view maps a [`SharedBacking`], unregistering it on drop keeps
    /// the backing's view list exact.
    shared: Option<Arc<Mutex<SharedState>>>,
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

/// A new region of `length` bytes, where the system likes or, if `low`, below
/// [`HEAP_START`] where it has a place there.
fn region(
    length: usize,
    how: u32,
    protection: PAGE_PROTECTION_FLAGS,
    low: bool,
) -> Result<*mut u8> {
    let mut wants = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: null_mut(),
        HighestEndingAddress: std::ptr::without_provenance_mut(HEAP_START - 1),
        Alignment: 0,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER {
        Anonymous1: MEM_EXTENDED_PARAMETER_0 {
            _bitfield: MemExtendedParameterAddressRequirements as u64,
        },
        Anonymous2: MEM_EXTENDED_PARAMETER_1 {
            Pointer: (&raw mut wants).cast(),
        },
    };
    let mut new = |parameters: u32| {
        // SAFETY: a new region, and the parameter outlives the call.
        unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                null(),
                length,
                how,
                protection,
                if parameters == 0 {
                    null_mut()
                } else {
                    &raw mut parameter
                },
                parameters,
            )
        }
    };
    let mut first = if low { new(1) } else { null_mut() };
    if first.is_null() {
        first = new(0);
    }
    if first.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    Ok(first.cast())
}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        Map::placeholder(length, false)
    }

    /// The same below [`HEAP_START`] if the system has a place there.
    pub fn reserve_low(length: usize) -> Result<Map> {
        Map::placeholder(length, true)
    }

    fn placeholder(length: usize, low: bool) -> Result<Map> {
        let length = length.max(1).next_multiple_of(alloc_granularity());
        let how = MEM_RESERVE | MEM_RESERVE_PLACEHOLDER;
        let first = region(length, how, PAGE_NOACCESS, low)?;
        Ok(Map::with_region(first, length, RegionKind::Placeholder))
    }

    /// `length` bytes to read and write, below [`HEAP_START`] if the system has a
    /// place there.
    fn committed_low(length: usize) -> Result<Map> {
        let length = length.max(1).next_multiple_of(page_size());
        let first = region(length, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, true)?;
        Ok(Map::with_region(first, length, RegionKind::Private))
    }

    fn with_region(first: *mut u8, length: usize, kind: RegionKind) -> Map {
        Map {
            first,
            length,
            regions: Mutex::new(vec![Region {
                offset: 0,
                length,
                kind,
                shared: None,
            }]),
        }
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
            // SAFETY: `[c_start..c_end)` is inside a live private or view region of this `Map`.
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

    /// Runs `write`, which writes pages that were opened for that.
    #[expect(
        clippy::unused_self,
        reason = "macOS keeps some of its mappings from it"
    )]
    pub fn written<R>(&self, write: impl FnOnce() -> R) -> R {
        write()
    }

    /// Maps `bytes` into a fresh mapping ready to be made executable.
    pub fn from_bytes(bytes: &[u8]) -> Result<Map> {
        let map = Map::committed_low(bytes.len())?;
        // SAFETY: the mapping has as many bytes as `bytes`, and nothing else has it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), map.first, bytes.len()) };
        Ok(map)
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

    /// Splits a placeholder region if needed and replaces `[from..from + span)`
    /// with a view of `mapping`.
    fn map_section_view(
        &self,
        from: usize,
        span: usize,
        mapping: HANDLE,
        shared: Option<Arc<Mutex<SharedState>>>,
    ) -> Result<*mut u8> {
        let gran = alloc_granularity();
        assert!(
            from.is_multiple_of(gran) && span.is_multiple_of(gran) && from + span <= self.length,
            "a range past the mapping"
        );
        if span == 0 {
            return Ok(self.first.wrapping_add(from));
        }
        let mut regions = self.regions.lock().unwrap_or_else(PoisonError::into_inner);
        let mut idx = regions
            .iter()
            .position(|r| r.offset <= from && from + span <= r.offset + r.length)
            .ok_or_else(|| Error::msg("mapping range is not within a single placeholder"))?;
        if regions[idx].kind != RegionKind::Placeholder {
            return Err(Error::msg("mapping range is already in use"));
        }
        let r_start = regions[idx].offset;
        let r_end = r_start + regions[idx].length;
        let target_end = from + span;

        if from > r_start {
            // SAFETY: splitting an owned placeholder at `from` (64 KiB aligned).
            let ok = unsafe {
                VirtualFree(
                    self.first.add(r_start).cast(),
                    from - r_start,
                    MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error().into());
            }
            regions[idx].length = from - r_start;
            idx += 1;
            regions.insert(
                idx,
                Region {
                    offset: from,
                    length: r_end - from,
                    kind: RegionKind::Placeholder,
                    shared: None,
                },
            );
        }

        if target_end < r_end {
            // SAFETY: splitting the remaining placeholder at `target_end` (64 KiB aligned).
            let ok = unsafe {
                VirtualFree(
                    self.first.add(from).cast(),
                    span,
                    MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error().into());
            }
            regions[idx].length = span;
            regions.insert(
                idx + 1,
                Region {
                    offset: target_end,
                    length: r_end - target_end,
                    kind: RegionKind::Placeholder,
                    shared: None,
                },
            );
        }

        // SAFETY: `[from..from + span)` is an exact placeholder of size `span`.
        let view = unsafe {
            MapViewOfFile3(
                mapping,
                GetCurrentProcess(),
                self.first.add(from).cast_const().cast(),
                0,
                span,
                MEM_REPLACE_PLACEHOLDER,
                PAGE_READWRITE,
                null_mut(),
                0,
            )
        };
        if view.Value.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        regions[idx].kind = RegionKind::View;
        regions[idx].shared = shared;
        Ok(view.Value.cast())
    }

    /// A file's `length` bytes, which are all of it, for reads and writes.
    pub fn shared(file: &File, length: usize) -> Result<Map> {
        // SAFETY: `file` is open for reads and writes, and the mapping is as long
        // as it is.
        let mapping = unsafe {
            CreateFileMappingW(file.as_raw_handle(), null(), PAGE_READWRITE, 0, 0, null())
        };
        if mapping.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        // At a place that the system picks: a view that replaces a placeholder
        // must be as long as it, and one of a file ends with the file's last page.
        // SAFETY: a new view of all of the mapping.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 0) };
        let mapped = io::Error::last_os_error();
        // SAFETY: `mapping` is a valid handle; the view holds its own reference.
        unsafe { CloseHandle(mapping) };
        if view.Value.is_null() {
            return Err(mapped.into());
        }
        let length = length.next_multiple_of(page_size());
        Ok(Map {
            first: view.Value.cast(),
            length,
            regions: Mutex::new(vec![Region {
                offset: 0,
                length,
                kind: RegionKind::View,
                shared: None,
            }]),
        })
    }

    /// Reads `length` bytes of `file` starting at `offset` into a committed mapping.
    pub fn file_range(file: &File, offset: u64, length: usize) -> Result<Map> {
        let map = Map::committed_low(length)?;
        // SAFETY: nothing else has the mapping, which has `length` bytes to write.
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
            // SAFETY: each region belongs to this `Map` and is released with its
            // matching Win32 API.
            unsafe {
                let ptr = self.first.add(region.offset);
                match region.kind {
                    RegionKind::Placeholder | RegionKind::Private => {
                        VirtualFree(ptr.cast(), 0, MEM_RELEASE);
                    }
                    RegionKind::View => {
                        if let Some(shared) = region.shared {
                            let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
                            let addr = ptr as usize;
                            if let Some(pos) = state.views.iter().position(|&v| v == addr) {
                                state.views.swap_remove(pos);
                            }
                            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: ptr.cast() });
                        } else {
                            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: ptr.cast() });
                        }
                    }
                }
            }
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
// Shared memory backing (`CreateFileMappingW` with `SEC_RESERVE`)
// ---------------------------------------------------------------------------

struct SharedState {
    committed: usize,
    views: Vec<usize>,
}

/// A pagefile-backed `SEC_RESERVE` section that multiple stores map at distinct
/// addresses and commit lazily on grow.
pub struct SharedBacking {
    handle: HANDLE,
    state: Arc<Mutex<SharedState>>,
}

// SAFETY: a Windows section handle is process-wide and thread-safe.
unsafe impl Send for SharedBacking {}
// SAFETY: mutable view and commit tracking is guarded by `Mutex`.
unsafe impl Sync for SharedBacking {}

impl SharedBacking {
    pub fn new(max_bytes: usize) -> Result<SharedBacking> {
        let handle = if max_bytes == 0 {
            null_mut()
        } else {
            let hi = (max_bytes as u64 >> 32) as u32;
            let lo = max_bytes as u32;
            // SAFETY: creates an anonymous pagefile-backed reserved section.
            let handle = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null(),
                    PAGE_READWRITE | SEC_RESERVE,
                    hi,
                    lo,
                    null(),
                )
            };
            if handle.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            handle
        };
        Ok(SharedBacking {
            handle,
            state: Arc::new(Mutex::new(SharedState {
                committed: 0,
                views: Vec::new(),
            })),
        })
    }

    pub fn map_into(&self, map: &Map, from: usize, length: usize) -> Result<()> {
        if length == 0 {
            return Ok(());
        }
        if self.handle.is_null() {
            return Err(Error::msg("cannot map a zero-sized shared memory backing"));
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let base =
            map.map_section_view(from, length, self.handle, Some(Arc::clone(&self.state)))?;
        if state.committed > 0 {
            // SAFETY: commits already-grown backing pages into this view's page tables.
            let ptr = unsafe {
                VirtualAlloc(
                    base.cast_const().cast(),
                    state.committed,
                    MEM_COMMIT,
                    PAGE_READWRITE,
                )
            };
            if ptr.is_null() {
                return Err(io::Error::last_os_error().into());
            }
        }
        state.views.push(base as usize);
        Ok(())
    }

    pub fn grow(&self, new_bytes: u64) -> Option<()> {
        let new = usize::try_from(new_bytes).ok()?;
        if self.handle.is_null() {
            return (new == 0).then_some(());
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if new <= state.committed {
            return Some(());
        }
        let old = state.committed;
        let delta = new - old;
        for &view in &state.views {
            // SAFETY: `view` is a live mapped view of this section (unregistered
            // under `self.state` before unmapping).
            let ptr = unsafe {
                VirtualAlloc(
                    (view + old) as *const c_void,
                    delta,
                    MEM_COMMIT,
                    PAGE_READWRITE,
                )
            };
            if ptr.is_null() {
                return None;
            }
        }
        state.committed = new;
        Some(())
    }
}

impl Drop for SharedBacking {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` is an owned section handle.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

// ---------------------------------------------------------------------------
// Futex wait / wake (`WaitOnAddress` + `WakeByAddressSingle`)
// ---------------------------------------------------------------------------

const BUCKETS: usize = 64;

type WaitMap = hd_base::HashMap<usize, VecDeque<Arc<AtomicU32>>>;

fn bucket_for(key: usize) -> &'static Mutex<WaitMap> {
    static TABLE: OnceLock<[Mutex<WaitMap>; BUCKETS]> = OnceLock::new();
    let table =
        TABLE.get_or_init(|| std::array::from_fn(|_| Mutex::new(hd_base::HashMap::default())));
    let hash = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15_usize)) >> 58;
    &table[hash & (BUCKETS - 1)]
}

/// Wakes up to `count` waiters on `word`.
#[expect(clippy::unnecessary_wraps, reason = "matches linux::futex_wake")]
pub fn futex_wake(word: &AtomicU32, count: u32) -> Result<u32> {
    let key = std::ptr::from_ref(word) as usize;
    let mut map = bucket_for(key)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut woken = 0u32;
    if let Some(queue) = map.get_mut(&key) {
        while woken < count
            && let Some(waiter) = queue.pop_front()
        {
            waiter.store(1, Ordering::Release);
            // SAFETY: `waiter` is kept alive by this `Arc` across `WakeByAddressSingle`.
            unsafe { WakeByAddressSingle(waiter.as_ptr().cast_const().cast()) };
            woken += 1;
        }
        if queue.is_empty() {
            map.remove(&key);
        }
    }
    Ok(woken)
}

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

/// Waits while `*word == expected`, for at most `timeout`.
pub fn futex_wait(
    word: &AtomicU32,
    expected: u32,
    timeout: Option<Duration>,
) -> Result<WaitResult> {
    let key = std::ptr::from_ref(word) as usize;
    let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
    let state = {
        let mut map = bucket_for(key)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if word.load(Ordering::SeqCst) != expected {
            return Ok(WaitResult::Mismatch);
        }
        if timeout.is_some_and(|d| d.is_zero()) {
            return Ok(WaitResult::TimedOut);
        }
        let state = Arc::new(AtomicU32::new(0));
        map.entry(key).or_default().push_back(Arc::clone(&state));
        state
    };
    let zero: u32 = 0;
    loop {
        if state.load(Ordering::Acquire) != 0 {
            return Ok(WaitResult::Ok);
        }
        let timeout_ms = if let Some(end) = deadline {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let ms = left.as_millis().max(1);
            u32::try_from(ms).unwrap_or(INFINITE - 1).min(INFINITE - 1)
        } else {
            INFINITE
        };
        // SAFETY: `state` and `zero` are live 4-byte aligned values.
        let ok = unsafe {
            WaitOnAddress(
                state.as_ptr().cast_const().cast(),
                (&raw const zero).cast(),
                size_of::<u32>(),
                timeout_ms,
            )
        };
        if ok == 0 {
            // SAFETY: `GetLastError` has no preconditions.
            let err = unsafe { GetLastError() };
            if err != ERROR_TIMEOUT {
                let mut map = bucket_for(key)
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(queue) = map.get_mut(&key)
                    && let Some(pos) = queue.iter().position(|w| Arc::ptr_eq(w, &state))
                {
                    queue.remove(pos);
                    if queue.is_empty() {
                        map.remove(&key);
                    }
                }
                return Err(io::Error::from_raw_os_error(err.cast_signed()).into());
            }
        }
    }
    let mut map = bucket_for(key)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(queue) = map.get_mut(&key)
        && let Some(pos) = queue.iter().position(|w| Arc::ptr_eq(w, &state))
    {
        queue.remove(pos);
        if queue.is_empty() {
            map.remove(&key);
        }
        return Ok(WaitResult::TimedOut);
    }
    // Already popped by a concurrent wake.
    Ok(WaitResult::Ok)
}

// ---------------------------------------------------------------------------
// Hardware trap handling (`AddVectoredExceptionHandler`)
// ---------------------------------------------------------------------------

thread_local! {
    /// The activation whose code this thread runs, or null.
    static RUNNING: Cell<*mut Activation> = const { Cell::new(null_mut()) };
}

static INSTALLED: OnceLock<()> = OnceLock::new();

/// Prepares the process to run compiled code by installing our first-chance
/// vectored exception handler once.
pub fn prepare_traps() {
    INSTALLED.get_or_init(|| {
        // SAFETY: `handle` only redirects exceptions on an active compiled-code stack.
        let registered = unsafe { AddVectoredExceptionHandler(1, Some(handle)) };
        assert!(
            !registered.is_null(),
            "failed to install Windows vectored exception handler"
        );
    });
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

/// Returns general-purpose register `n` in x86-64 encoding order (`0 = rax .. 15 = r15`).
fn gpr(ctx: &CONTEXT, n: u8) -> i64 {
    let val = match n {
        0 => ctx.Rax,
        1 => ctx.Rcx,
        2 => ctx.Rdx,
        3 => ctx.Rbx,
        4 => ctx.Rsp,
        5 => ctx.Rbp,
        6 => ctx.Rsi,
        7 => ctx.Rdi,
        8 => ctx.R8,
        9 => ctx.R9,
        10 => ctx.R10,
        11 => ctx.R11,
        12 => ctx.R12,
        13 => ctx.R13,
        14 => ctx.R14,
        15 => ctx.R15,
        _ => 0,
    };
    val.cast_signed()
}

unsafe extern "system" fn handle(info: *mut EXCEPTION_POINTERS) -> i32 {
    let activation = RUNNING.get();
    if activation.is_null() || info.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: Windows passes valid `EXCEPTION_POINTERS`, and `activation` is
    // live on this thread while `Running` is active.
    unsafe {
        let record = &*(*info).ExceptionRecord;
        let ctx = &mut *(*info).ContextRecord;
        let stack = ctx.Rsp as usize;
        if !((*activation).low..=(*activation).high).contains(&stack) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let rip = ctx.Rip as usize;
        let activation = &mut *activation;
        let trap = match record.ExceptionCode {
            EXCEPTION_ACCESS_VIOLATION => {
                let address = if record.NumberParameters >= 2 {
                    record.ExceptionInformation[1]
                } else {
                    0
                };
                fault(address, ctx.R15 as usize, activation)
            }
            EXCEPTION_ILLEGAL_INSTRUCTION => crate::arch::decode_trap_sigill(rip, activation),
            EXCEPTION_INT_DIVIDE_BY_ZERO if crate::arch::divides_by_zero(rip, |n| gpr(ctx, n)) => {
                crate::Trap::IntegerDivisionByZero as u64
            }
            EXCEPTION_INT_DIVIDE_BY_ZERO | EXCEPTION_INT_OVERFLOW => {
                crate::Trap::IntegerOverflow as u64
            }
            EXCEPTION_GUARD_PAGE | EXCEPTION_STACK_OVERFLOW => crate::Trap::StackOverflow as u64,
            _ => return EXCEPTION_CONTINUE_SEARCH,
        };
        activation.trap = trap;
        activation.pc = rip;
        activation.stack = stack;
        activation.fp = ctx.Rbp as usize;
        ctx.Rcx = std::ptr::from_mut(activation) as u64;
        ctx.Rip = leave_trapped as *const () as u64;
        EXCEPTION_CONTINUE_EXECUTION
    }
}

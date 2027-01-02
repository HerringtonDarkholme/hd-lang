//! Linux implementation of OS primitives: `mmap`/`mprotect`, `memfd_create`
//! and `futex`.
#![allow(unsafe_code)]

use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rustix::mm::{MapFlags, MprotectFlags, ProtFlags, mmap, mmap_anonymous, mprotect, munmap};
use rustix::thread::futex;

use super::Protect;
use crate::Result;
use crate::memory::WaitResult;
use crate::switch::Activation;

/// The host's memory protection granularity, queried once.
pub fn page_size() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    *PAGE.get_or_init(|| rustix::param::page_size().max(4096))
}

/// The address of the function `name` of the libraries that the process has.
#[cfg(not(all(target_env = "musl", target_feature = "crt-static")))]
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
}

// SAFETY: the address space belongs to the process, not to a thread.
unsafe impl Send for Map {}
// SAFETY: as above; who writes to it is its users' concern.
unsafe impl Sync for Map {}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        let length = length.next_multiple_of(page_size());
        let flags = MapFlags::PRIVATE | MapFlags::NORESERVE;
        // SAFETY: a new mapping at a free place.
        let first = unsafe { mmap_anonymous(null_mut(), length, ProtFlags::empty(), flags)? };
        Ok(Map {
            first: first.cast(),
            length,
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
        if start == end {
            return Ok(());
        }
        let flags = match how {
            Protect::ReadOnly => MprotectFlags::READ,
            Protect::ReadWrite => MprotectFlags::READ | MprotectFlags::WRITE,
            Protect::ReadExec => MprotectFlags::READ | MprotectFlags::EXEC,
        };
        // SAFETY: the pages are of this mapping.
        unsafe { mprotect(self.first.add(start).cast(), end - start, flags)? };
        Ok(())
    }

    /// Maps `bytes` into a fresh mapping ready to be made executable.
    pub fn from_bytes(bytes: &[u8]) -> Result<Map> {
        let map = Map::reserve(bytes.len().max(1))?;
        map.open(0, bytes.len())?;
        // SAFETY: the mapping is as long as `bytes`, and nothing else has it.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), map.first(), bytes.len()) };
        Ok(map)
    }

    /// Makes `[from..from + length]` executable (and flushes icache if needed).
    pub fn make_executable(&self, from: usize, length: usize) -> Result<()> {
        // SAFETY: range is within the mapping.
        unsafe { crate::arch::flush_icache(self.first.add(from), length) };
        self.protect(from, length, Protect::ReadExec)
    }

    /// Puts `length` bytes of a file descriptor at `from`, shared with whoever
    /// else maps them.
    fn share_fd(&self, from: usize, length: usize, file: BorrowedFd<'_>) -> Result<()> {
        let page = page_size();
        assert!(
            from.is_multiple_of(page) && from + length <= self.length,
            "a range past the mapping"
        );
        if length == 0 {
            return Ok(());
        }
        let access = ProtFlags::READ | ProtFlags::WRITE;
        // SAFETY: it replaces pages of this mapping alone.
        unsafe {
            mmap(
                self.first.add(from).cast(),
                length,
                access,
                MapFlags::SHARED | MapFlags::FIXED,
                file,
                0,
            )?;
        }
        Ok(())
    }

    /// A file's `length` bytes, which are all of it, for reads and writes.
    pub fn shared(file: &File, length: usize) -> Result<Map> {
        let map = Map::reserve(length)?;
        map.share_fd(0, length, file.as_fd())?;
        Ok(map)
    }

    /// `length` bytes of `file` starting at page-aligned `offset`, mapped
    /// read-only (later made executable in part).
    pub fn file_range(file: &File, offset: u64, length: usize) -> Result<Map> {
        if !offset.is_multiple_of(page_size() as u64) {
            return Err(crate::Error::msg("image offset is not page-aligned"));
        }
        // SAFETY: a new mapping at a free place from a page-aligned offset.
        let first = unsafe {
            mmap(
                null_mut(),
                length,
                ProtFlags::READ,
                MapFlags::PRIVATE,
                file.as_fd(),
                offset,
            )?
        };
        Ok(Map {
            first: first.cast(),
            length: length.next_multiple_of(page_size()),
        })
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: this made the mapping, and its users went before it.
        let _ = unsafe { munmap(self.first.cast(), self.length) };
    }
}

/// Prepares a reserved stack mapping: opens the usable stack above the guard zone.
pub fn prepare_stack(map: &Map, guard: usize, size: usize) -> Result<()> {
    map.open(guard, size)
}

/// Re-arms the stack overflow guard after a stack-overflow trap (no-op on
/// Linux, where the guard zone stays `PROT_NONE`).
pub fn reset_stack_guard(_activation: &Activation) {}

// ---------------------------------------------------------------------------
// Shared memory backing (`memfd_create`)
// ---------------------------------------------------------------------------

/// A file-in-memory backing that multiple stores can map at distinct addresses.
pub struct SharedBacking {
    file: OwnedFd,
}

impl SharedBacking {
    pub fn new(_max_bytes: usize) -> Result<SharedBacking> {
        let file = rustix::fs::memfd_create("hd-heap", rustix::fs::MemfdFlags::CLOEXEC)?;
        Ok(SharedBacking { file })
    }

    pub fn map_into(&self, map: &Map, from: usize, length: usize) -> Result<()> {
        map.share_fd(from, length, self.file.as_fd())
    }

    pub fn grow(&self, new_bytes: u64) -> Option<()> {
        rustix::fs::ftruncate(&self.file, new_bytes).ok()
    }
}

// ---------------------------------------------------------------------------
// Futex wait / wake
// ---------------------------------------------------------------------------

/// Wakes up to `count` waiters on `word`.
///
/// The kernel's futex of a shared mapping keys on the underlying file offset,
/// so it works across views mapped at different virtual addresses.
pub fn futex_wake(word: &AtomicU32, count: u32) -> Result<u32> {
    let count = count.min(i32::MAX.cast_unsigned());
    Ok(u32::try_from(futex::wake(word, futex::Flags::empty(), count)?).unwrap_or(u32::MAX))
}

/// Waits while `*word == expected`, or for less. The word is one of this process
/// alone, which the kernel finds by its address, without the lock of the mappings.
/// What `std.rt.sys` waits with is private too, as each only wakes its like.
pub fn address_wait(word: &AtomicU32, expected: u32) {
    // An error says that the word differs or that a signal came.
    let _ = futex::wait(word, futex::Flags::PRIVATE, expected, None);
}

/// Wakes all that wait at `word`, which need not be there any more.
pub fn address_wake(word: *const AtomicU32) {
    const WAKE: i32 = libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG;
    // SAFETY: the kernel only looks up the address, and reads nothing there.
    unsafe {
        libc::syscall(libc::SYS_futex, word, WAKE, i32::MAX);
    }
}

/// Waits while `*word == expected`, for at most `timeout`.
pub fn futex_wait(
    word: &AtomicU32,
    expected: u32,
    timeout: Option<Duration>,
) -> Result<WaitResult> {
    let end = timeout.and_then(|timeout| std::time::Instant::now().checked_add(timeout));
    loop {
        if word.load(Ordering::SeqCst) != expected {
            return Ok(WaitResult::Mismatch);
        }
        let left = end.map(|end| end.saturating_duration_since(std::time::Instant::now()));
        let left = left.map(|left| futex::Timespec {
            tv_sec: left.as_secs().try_into().unwrap_or(i64::MAX),
            tv_nsec: left.subsec_nanos().into(),
        });
        match futex::wait(word, futex::Flags::empty(), expected, left.as_ref()) {
            Ok(()) => return Ok(WaitResult::Ok),
            Err(rustix::io::Errno::AGAIN) => return Ok(WaitResult::Mismatch),
            Err(rustix::io::Errno::TIMEDOUT) => return Ok(WaitResult::TimedOut),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

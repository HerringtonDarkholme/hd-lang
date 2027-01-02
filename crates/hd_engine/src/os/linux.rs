//! Linux implementation of OS primitives: `mmap`/`mprotect`, `memfd_create`
//! and `futex`.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::fs::File;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

use rustix::mm::{MapFlags, MprotectFlags, ProtFlags, mmap, mmap_anonymous, mprotect, munmap};
use rustix::thread::futex;

use super::{HEAP_START, Protect};
use crate::Result;
use crate::memory::WaitResult;
use crate::switch::Activation;

/// The host's memory protection granularity, queried once.
pub fn page_size() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    *PAGE.get_or_init(|| rustix::param::page_size().max(4096))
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
}

// SAFETY: the address space belongs to the process, not to a thread.
unsafe impl Send for Map {}
// SAFETY: as above; who writes to it is its users' concern.
unsafe impl Sync for Map {}

/// The next place below [`HEAP_START`] to ask the system for, `length` bytes long, or
/// null if there can be none. The first is random, as the system's own places are, so
/// that no address of the code is known.
///
/// This randomizes less than the system does: an image starts at one of 2^23 places,
/// the pages of 32 GiB, where Linux has 2^28 for a mapping on x86-64. Who has to
/// guess an address of the code needs 1/32 of the tries. It is the price of one
/// comparison with [`HEAP_START`] in place of two and a load for each count.
fn low_place(length: usize) -> *mut c_void {
    /// Above what the system keeps free for mappings with 32-bit addresses, and a
    /// program that is not position-independent.
    const LOW: usize = 1 << 32;
    static NEXT: OnceLock<AtomicUsize> = OnceLock::new();
    let next = NEXT.get_or_init(|| {
        #[expect(
            clippy::disallowed_types,
            reason = "a random number of the process, and no table"
        )]
        let random = RandomState::new().build_hasher().finish() as usize;
        AtomicUsize::new(LOW + random % (HEAP_START / 2) / page_size() * page_size())
    });
    if length > HEAP_START / 4 {
        return null_mut();
    }
    let after = |at: usize| (if at + length > HEAP_START { LOW } else { at }) + length;
    let was = next.update(Ordering::Relaxed, Ordering::Relaxed, after);
    std::ptr::without_provenance_mut(after(was) - length)
}

impl Map {
    /// `length` bytes, which no access may touch yet.
    pub fn reserve(length: usize) -> Result<Map> {
        Map::reserve_at(null_mut(), length)
    }

    /// The same below [`HEAP_START`] if the system has a place there.
    pub fn reserve_low(length: usize) -> Result<Map> {
        let length = length.next_multiple_of(page_size());
        Map::low(length, |at| Map::reserve_at(at, length))
    }

    /// At `at`, or where the system likes if that is taken.
    fn reserve_at(at: *mut c_void, length: usize) -> Result<Map> {
        let length = length.next_multiple_of(page_size());
        let flags = MapFlags::PRIVATE | MapFlags::NORESERVE;
        // SAFETY: a new mapping at a free place.
        let first = unsafe { mmap_anonymous(at, length, ProtFlags::empty(), flags)? };
        Ok(Map {
            first: first.cast(),
            length,
        })
    }

    /// What `map` maps at one of a few low places, or else where the system likes.
    fn low(length: usize, map: impl Fn(*mut c_void) -> Result<Map>) -> Result<Map> {
        for _ in 0..4 {
            let at = low_place(length);
            if at.is_null() {
                break;
            }
            let got = map(at)?;
            if got.first as usize + length <= HEAP_START {
                return Ok(got);
            }
        }
        map(null_mut())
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
        let map = Map::reserve_low(bytes.len().max(1))?;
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
        let pages = length.next_multiple_of(page_size());
        Map::low(pages, |at| {
            let (access, flags) = (ProtFlags::READ, MapFlags::PRIVATE);
            // SAFETY: a new mapping at a free place from a page-aligned offset.
            let first = unsafe { mmap(at, length, access, flags, file.as_fd(), offset)? };
            Ok(Map {
                first: first.cast(),
                length: pages,
            })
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

/// Waits while `*word == expected`, or for less.
pub fn address_wait(word: &AtomicU32, expected: u32) {
    // An error says that the word differs or that a signal came.
    let _ = futex::wait(word, futex::Flags::empty(), expected, None);
}

/// Wakes all that wait at `word`, which need not be there any more.
pub fn address_wake(word: *const AtomicU32) {
    // SAFETY: the kernel only looks up the address, and reads nothing there.
    unsafe {
        libc::syscall(libc::SYS_futex, word, libc::FUTEX_WAKE, i32::MAX);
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

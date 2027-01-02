//! macOS implementation of OS primitives: `MAP_JIT` with W^X toggle
//! (`pthread_jit_write_protect_np`), unlinked-file shared memory backing,
//! striped wait table for atomic wait/notify, and Mach-O/POSIX `sigaction`
//! trap handling.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::{Protect, fault};
use crate::memory::WaitResult;
use crate::switch::{Activation, leave_trapped};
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

    /// Puts `length` bytes of a file descriptor at `from`, shared with whoever
    /// else maps them.
    fn share_fd(&self, from: usize, length: usize, fd: RawFd) -> Result<()> {
        let page = page_size();
        assert!(
            from.is_multiple_of(page) && from + length <= self.length,
            "a range past the mapping"
        );
        if length == 0 {
            return Ok(());
        }
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        let flags = libc::MAP_SHARED | libc::MAP_FIXED;
        // SAFETY: it replaces pages of this mapping alone.
        let res = unsafe { libc::mmap(self.first.add(from).cast(), length, prot, flags, fd, 0) };
        if res == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// A file's `length` bytes, which are all of it, for reads and writes.
    pub fn shared(file: &File, length: usize) -> Result<Map> {
        let map = Map::reserve(length)?;
        map.share_fd(0, length, file.as_raw_fd())?;
        Ok(map)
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

/// Allocates `bytes` of zero-initialized read-write virtual memory aligned to
/// `align`. Returns null on invalid arguments or OOM.
///
/// Prior art: mimalloc's `mi_os_mem_alloc_aligned` — over-reserves
/// `bytes + align - page_size()` when `align > page_size()`, aligns up, and
/// trims leading and trailing slack pages with `munmap`.
///
/// Cost: O(1) syscalls (`1 mmap` at page alignment, at most `1 mmap + 2 munmap`
/// for super-page alignment).
#[must_use]
pub fn os_alloc(bytes: usize, align: usize) -> *mut u8 {
    let page = page_size();
    if !super::valid_os_alloc_args(bytes, align, page) {
        return null_mut();
    }
    let prot = libc::PROT_READ | libc::PROT_WRITE;
    let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
    if align == page {
        // SAFETY: fresh private anonymous mapping at a kernel-chosen address.
        let raw = unsafe { libc::mmap(null_mut(), bytes, prot, flags, -1, 0) };
        return if raw == libc::MAP_FAILED {
            null_mut()
        } else {
            raw.cast()
        };
    }
    let Some(reserve) = bytes.checked_add(align - page) else {
        return null_mut();
    };
    // SAFETY: fresh private anonymous mapping; slack pages are unmapped below.
    let raw = unsafe { libc::mmap(null_mut(), reserve, prot, flags, -1, 0) };
    if raw == libc::MAP_FAILED {
        return null_mut();
    }
    let base = raw as usize;
    let Some(aligned) = base.checked_next_multiple_of(align) else {
        // SAFETY: `raw` is the live `reserve`-byte mapping returned above.
        unsafe { libc::munmap(raw, reserve) };
        return null_mut();
    };
    let prefix = aligned - base;
    let suffix = (base + reserve) - (aligned + bytes);
    if prefix > 0 {
        // SAFETY: leading slack `[base..aligned)` is page-aligned and disjoint.
        unsafe { libc::munmap(raw, prefix) };
    }
    if suffix > 0 {
        // SAFETY: trailing slack `[aligned + bytes..base + reserve)` is page-aligned and disjoint.
        unsafe { libc::munmap((aligned + bytes) as *mut libc::c_void, suffix) };
    }
    aligned as *mut u8
}

/// Releases a segment returned by [`os_alloc`]. No-op if `ptr` is null or
/// `bytes == 0`.
///
/// # Safety
/// `ptr` must be null or a live pointer returned by `os_alloc(bytes, _)` that
/// is no longer accessed by any thread.
pub unsafe fn os_free(ptr: *mut u8, bytes: usize) {
    if ptr.is_null() || bytes == 0 {
        return;
    }
    // SAFETY: caller guarantees `[ptr..ptr + bytes)` is a live `os_alloc` mapping.
    unsafe { libc::munmap(ptr.cast(), bytes) };
}

/// Re-arms the stack overflow guard after a stack-overflow trap (no-op on
/// macOS, where the guard zone stays `PROT_NONE`).
pub fn reset_stack_guard(_activation: &Activation) {}

// ---------------------------------------------------------------------------
// Shared memory backing (unlinked temporary file)
// ---------------------------------------------------------------------------

/// A file-backed shared memory region that multiple stores can map at distinct
/// addresses and grow repeatedly with `ftruncate`. (macOS `shm_open` rejects a
/// second `ftruncate` with `EINVAL`.)
pub struct SharedBacking {
    file: OwnedFd,
}

impl SharedBacking {
    pub fn new(_max_bytes: usize) -> Result<SharedBacking> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..16 {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("hd-heap-{pid}-{seq}"));
            let cpath = CString::new(path.as_os_str().as_bytes())
                .map_err(|_| Error::msg("temp path contains NUL"))?;
            let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
            // SAFETY: a valid C string, and a mode for the file it makes.
            let fd = unsafe { libc::open(cpath.as_ptr(), flags, 0o600 as libc::c_uint) };
            if fd >= 0 {
                // SAFETY: a valid C string. The file goes from its folder at
                // once, so that a process that is killed leaves none.
                unsafe { libc::unlink(cpath.as_ptr()) };
                // SAFETY: `open` gave this descriptor, and nothing else has it.
                let file = unsafe { OwnedFd::from_raw_fd(fd) };
                return Ok(SharedBacking { file });
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::AlreadyExists {
                return Err(err.into());
            }
        }
        Err(Error::msg("could not create shared memory backing file"))
    }

    pub fn map_into(&self, map: &Map, from: usize, length: usize) -> Result<()> {
        map.share_fd(from, length, self.file.as_raw_fd())
    }

    pub fn grow(&self, new_bytes: u64) -> Option<()> {
        let size = libc::off_t::try_from(new_bytes).ok()?;
        // SAFETY: `self.file` is an open writable regular file descriptor.
        (unsafe { libc::ftruncate(self.file.as_raw_fd(), size) } == 0).then_some(())
    }
}

// ---------------------------------------------------------------------------
// Futex wait / wake (64-bucket striped wait table on canonical word address)
// ---------------------------------------------------------------------------

const BUCKETS: usize = 64;

struct Waiter {
    cond: Condvar,
    woken: AtomicBool,
}

type WaitMap = hd_base::HashMap<usize, VecDeque<Arc<Waiter>>>;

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
            waiter.woken.store(true, Ordering::Release);
            waiter.cond.notify_one();
            woken += 1;
        }
        if queue.is_empty() {
            map.remove(&key);
        }
    }
    Ok(woken)
}

/// Waits while `*word == expected`, for at most `timeout`.
pub fn futex_wait(
    word: &AtomicU32,
    expected: u32,
    timeout: Option<Duration>,
) -> Result<WaitResult> {
    let key = std::ptr::from_ref(word) as usize;
    let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
    let mut map = bucket_for(key)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if word.load(Ordering::SeqCst) != expected {
        return Ok(WaitResult::Mismatch);
    }
    let waiter = Arc::new(Waiter {
        cond: Condvar::new(),
        woken: AtomicBool::new(false),
    });
    map.entry(key).or_default().push_back(waiter.clone());
    loop {
        if waiter.woken.load(Ordering::Acquire) {
            return Ok(WaitResult::Ok);
        }
        if let Some(end) = deadline {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                if let Some(queue) = map.get_mut(&key)
                    && let Some(pos) = queue.iter().position(|w| Arc::ptr_eq(w, &waiter))
                {
                    queue.remove(pos);
                    if queue.is_empty() {
                        map.remove(&key);
                    }
                    return Ok(WaitResult::TimedOut);
                }
                // Already popped by a concurrent wake.
                return Ok(WaitResult::Ok);
            }
            let (guard, _) = waiter
                .cond
                .wait_timeout(map, left)
                .unwrap_or_else(PoisonError::into_inner);
            map = guard;
        } else {
            map = waiter
                .cond
                .wait(map)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

// ---------------------------------------------------------------------------
// Hardware trap handling (`sigaction` + `sigaltstack`)
// ---------------------------------------------------------------------------

thread_local! {
    /// The activation whose code this thread runs, or null.
    static RUNNING: Cell<*mut Activation> = const { Cell::new(null_mut()) };
    static STACK: SignalStack = SignalStack::new();
}

/// Signal stack size (must exceed macOS `MINSIGSTKSZ` = 32 KiB on arm64).
const STACK_SIZE: usize = 64 << 10;

struct SignalStack(Option<*mut libc::c_void>);

impl SignalStack {
    fn new() -> SignalStack {
        // SAFETY: valid pointers; stack stays mapped until thread exit.
        unsafe {
            let mut old: libc::stack_t = std::mem::zeroed();
            libc::sigaltstack(std::ptr::null(), &raw mut old);
            if old.ss_flags & libc::SS_DISABLE == 0 && old.ss_size >= STACK_SIZE {
                return SignalStack(None);
            }
            let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
            let access = libc::PROT_READ | libc::PROT_WRITE;
            let stack = libc::mmap(null_mut(), STACK_SIZE, access, flags, -1, 0);
            if stack == libc::MAP_FAILED {
                return SignalStack(None);
            }
            let new = libc::stack_t {
                ss_sp: stack,
                ss_flags: 0,
                ss_size: STACK_SIZE,
            };
            libc::sigaltstack(&raw const new, null_mut());
            SignalStack(Some(stack))
        }
    }
}

impl Drop for SignalStack {
    fn drop(&mut self) {
        if let Some(stack) = self.0 {
            // SAFETY: nothing runs on this stack at thread exit.
            unsafe {
                let mut off: libc::stack_t = std::mem::zeroed();
                off.ss_flags = libc::SS_DISABLE;
                off.ss_size = STACK_SIZE;
                libc::sigaltstack(&raw const off, null_mut());
                libc::munmap(stack, STACK_SIZE);
            }
        }
    }
}

const SIGNALS: [libc::c_int; 3] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL];

static BEFORE: OnceLock<[libc::sigaction; 3]> = OnceLock::new();

/// Prepares the thread to run compiled code.
pub fn prepare_traps() {
    BEFORE.get_or_init(|| {
        SIGNALS.map(|signal| {
            // SAFETY: handler only performs async-signal-safe register updates.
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
    // SAFETY: kernel provides valid siginfo/ucontext; activation is live on this thread.
    unsafe {
        if handle_arch(signal, info, context, activation) {
            return;
        }
        pass_on(signal, info, context);
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn handle_arch(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
    activation: *mut Activation,
) -> bool {
    // SAFETY: caller guarantees valid ucontext_t and live activation.
    unsafe {
        let uctx = &mut *context.cast::<libc::ucontext_t>();
        let ss = &mut (*uctx.uc_mcontext).__ss;
        let stack = ss.__sp as usize;
        if activation.is_null() || stack < (*activation).low || stack > (*activation).high {
            return false;
        }
        let activation = &mut *activation;
        let pc = ss.__pc as usize;
        let trap = match signal {
            libc::SIGILL => crate::arch::decode_trap_insn(pc),
            _ => fault((*info).si_addr as usize, ss.__x[28] as usize, activation),
        };
        activation.trap = trap;
        activation.pc = pc;
        activation.stack = stack;
        activation.fp = ss.__fp as usize;
        activation.lr = ss.__lr as usize;
        ss.__x[0] = std::ptr::from_mut(activation) as u64;
        ss.__pc = leave_trapped as *const () as u64;
        true
    }
}

unsafe fn pass_on(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let Some(at) = SIGNALS.iter().position(|s| *s == signal) else {
        return;
    };
    let Some(before) = BEFORE.get().map(|before| &before[at]) else {
        return;
    };
    // SAFETY: restores or chains the previous handler installed for this signal.
    unsafe {
        match before.sa_sigaction {
            libc::SIG_DFL | libc::SIG_IGN => {
                libc::sigaction(signal, before, null_mut());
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

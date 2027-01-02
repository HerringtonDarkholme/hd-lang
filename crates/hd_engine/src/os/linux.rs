//! Linux implementation of OS primitives: `mmap`/`mprotect`, `memfd_create`,
//! `futex`, and POSIX `sigaction` trap handling.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rustix::mm::{
    Advice, MapFlags, MprotectFlags, ProtFlags, madvise, mmap, mmap_anonymous, mprotect, munmap,
};
use rustix::thread::futex;

use super::{Protect, fault};
use crate::Result;
use crate::memory::WaitResult;
use crate::switch::{Activation, leave_trapped};

/// The host's memory protection granularity, queried once.
pub fn page_size() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    *PAGE.get_or_init(|| rustix::param::page_size().max(4096))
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

/// Allocates `bytes` of zero-initialized read-write virtual memory aligned to
/// `align`. Returns null on invalid arguments or OOM.
///
/// Prior art: mimalloc's `mi_os_mem_alloc_aligned` — over-reserves
/// `bytes + align - page_size()` when `align > page_size()`, aligns up, and
/// trims leading and trailing slack pages with `munmap`.
///
/// A mapping of [`LARGE`] bytes or more asks for 2 MiB pages, as jemalloc's
/// `thp` and mimalloc's `allow_thp` do: a first write then clears 2 MiB for one
/// fault, not 512. A page is used for what is written alone, so it adds less
/// than 2 MiB, an eighth of the least such mapping.
///
/// Cost: O(1) syscalls (`1 mmap` at page alignment, at most `1 mmap + 2 munmap`
/// for super-page alignment, and `1 madvise` for a large one).
#[must_use]
pub fn os_alloc(bytes: usize, align: usize) -> *mut u8 {
    let page = page_size();
    if !super::valid_os_alloc_args(bytes, align, page) {
        return null_mut();
    }
    let prot = ProtFlags::READ | ProtFlags::WRITE;
    // Without `NORESERVE`, as glibc's malloc: the kernel then refuses a request
    // for more than the machine has, which panics `heap-exhausted`, and does not
    // kill the process once the pages are written.
    let flags = MapFlags::PRIVATE;
    if align == page {
        // SAFETY: fresh private anonymous mapping at a kernel-chosen address.
        return unsafe { mmap_anonymous(null_mut(), bytes, prot, flags) }
            .map_or(null_mut(), <*mut libc::c_void>::cast);
    }
    let Some(reserve) = bytes.checked_add(align - page) else {
        return null_mut();
    };
    // SAFETY: fresh private anonymous mapping; slack pages are unmapped below.
    let Ok(raw) = (unsafe { mmap_anonymous(null_mut(), reserve, prot, flags) }) else {
        return null_mut();
    };
    let base = raw as usize;
    let Some(aligned) = base.checked_next_multiple_of(align) else {
        // SAFETY: `raw` is the live `reserve`-byte mapping returned above.
        let _ = unsafe { munmap(raw, reserve) };
        return null_mut();
    };
    let prefix = aligned - base;
    let suffix = (base + reserve) - (aligned + bytes);
    if prefix > 0 {
        // SAFETY: leading slack `[base..aligned)` is page-aligned and disjoint.
        let _ = unsafe { munmap(raw, prefix) };
    }
    if suffix > 0 {
        // SAFETY: trailing slack `[aligned + bytes..base + reserve)` is page-aligned and disjoint.
        let _ = unsafe { munmap((aligned + bytes) as *mut std::ffi::c_void, suffix) };
    }
    if bytes >= LARGE && align >= LARGE_PAGE {
        // SAFETY: the live private mapping made above. A kernel without large
        // pages refuses, which changes nothing.
        let _ = unsafe { madvise(aligned as *mut _, bytes, Advice::LinuxHugepage) };
    }
    aligned as *mut u8
}

/// The size of a large page on x86-64, and on `AArch64` with pages of 4 KiB.
const LARGE_PAGE: usize = 2 << 20;
/// The fewest bytes of a mapping that asks for large pages.
const LARGE: usize = 16 << 20;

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
    let _ = unsafe { munmap(ptr.cast(), bytes) };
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

// ---------------------------------------------------------------------------
// Hardware trap handling (`sigaction`)
// ---------------------------------------------------------------------------

thread_local! {
    /// The activation whose code this thread runs, or null.
    static RUNNING: Cell<*mut Activation> = const { Cell::new(std::ptr::null_mut()) };
    static STACK: SignalStack = SignalStack::new();
}

/// Signal stack size: at least 64 KiB and at least two host pages (128 KiB on
/// 64 KiB-page ARM64 Linux kernels, leaving room for FPSIMD/SVE signal frames).
fn signal_stack_size() -> usize {
    (64 << 10).max(2 * page_size())
}

/// The thread's signal stack, unless it has one as large.
struct SignalStack(Option<(*mut libc::c_void, usize)>);

impl SignalStack {
    fn new() -> SignalStack {
        let size = signal_stack_size();
        // SAFETY: the calls get valid pointers, and the stack stays mapped
        // until the thread ends (`drop`).
        unsafe {
            let mut old: libc::stack_t = std::mem::zeroed();
            libc::sigaltstack(std::ptr::null(), &raw mut old);
            if old.ss_flags & libc::SS_DISABLE == 0 && old.ss_size >= size {
                return SignalStack(None);
            }
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let access = libc::PROT_READ | libc::PROT_WRITE;
            let stack = libc::mmap(std::ptr::null_mut(), size, access, flags, -1, 0);
            if stack == libc::MAP_FAILED {
                return SignalStack(None);
            }
            let new = libc::stack_t {
                ss_sp: stack,
                ss_flags: 0,
                ss_size: size,
            };
            libc::sigaltstack(&raw const new, std::ptr::null_mut());
            SignalStack(Some((stack, size)))
        }
    }
}

impl Drop for SignalStack {
    fn drop(&mut self) {
        if let Some((stack, size)) = self.0 {
            // SAFETY: nothing runs on the stack, which this made.
            unsafe {
                let mut off: libc::stack_t = std::mem::zeroed();
                off.ss_flags = libc::SS_DISABLE;
                off.ss_size = size;
                libc::sigaltstack(&raw const off, std::ptr::null_mut());
                libc::munmap(stack, size);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
const SIGNALS: [libc::c_int; 4] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE];
#[cfg(target_arch = "aarch64")]
const SIGNALS: [libc::c_int; 3] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL];

/// What handled each signal before.
static BEFORE: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();

/// Prepares the thread to run compiled code.
pub fn prepare_traps() {
    BEFORE.get_or_init(|| {
        SIGNALS.map(|signal| {
            // SAFETY: the handler keeps to what one may do in one. Each
            // structure is valid when zero.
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
    // SAFETY: the kernel gives both, and a running activation is live. Only
    // this thread uses it.
    unsafe {
        if handle_arch(signal, info, context, activation) {
            return;
        }
        pass_on(signal, info, context);
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn handle_arch(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
    activation: *mut Activation,
) -> bool {
    /// Registers in x86-64 instruction encoding order (`0 = rax .. 15 = r15`).
    const ORDER: [libc::c_int; 16] = [
        libc::REG_RAX,
        libc::REG_RCX,
        libc::REG_RDX,
        libc::REG_RBX,
        libc::REG_RSP,
        libc::REG_RBP,
        libc::REG_RSI,
        libc::REG_RDI,
        libc::REG_R8,
        libc::REG_R9,
        libc::REG_R10,
        libc::REG_R11,
        libc::REG_R12,
        libc::REG_R13,
        libc::REG_R14,
        libc::REG_R15,
    ];
    // SAFETY: caller guarantees valid ucontext_t and live activation.
    unsafe {
        let registers = &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs;
        let of = |register: libc::c_int| {
            registers[register.cast_unsigned() as usize].cast_unsigned() as usize
        };
        let stack = of(libc::REG_RSP);
        if activation.is_null() || stack < (*activation).low || stack > (*activation).high {
            return false;
        }
        let activation = &mut *activation;
        let rip = of(libc::REG_RIP);
        let trap = match signal {
            libc::SIGILL => crate::arch::decode_trap_sigill(rip, activation),
            libc::SIGFPE
                if crate::arch::divides_by_zero(rip, |n| {
                    registers[ORDER[usize::from(n)].cast_unsigned() as usize]
                }) =>
            {
                crate::Trap::IntegerDivisionByZero as u64
            }
            libc::SIGFPE => crate::Trap::IntegerOverflow as u64,
            _ => fault((*info).si_addr() as usize, of(libc::REG_R15), activation),
        };
        activation.trap = trap;
        activation.pc = rip;
        activation.stack = stack;
        registers[libc::REG_RDI as usize] = std::ptr::from_mut(activation) as i64;
        registers[libc::REG_RIP as usize] = leave_trapped as *const () as i64;
        true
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
        let mctx = &mut (*context.cast::<libc::ucontext_t>()).uc_mcontext;
        let stack = mctx.sp as usize;
        if activation.is_null() || stack < (*activation).low || stack > (*activation).high {
            return false;
        }
        let activation = &mut *activation;
        let pc = mctx.pc as usize;
        let trap = match signal {
            libc::SIGILL => crate::arch::decode_trap_insn(pc),
            _ => fault(
                (*info).si_addr() as usize,
                mctx.regs[28] as usize,
                activation,
            ),
        };
        activation.trap = trap;
        activation.pc = pc;
        activation.stack = stack;
        activation.fp = mctx.regs[29] as usize;
        activation.lr = mctx.regs[30] as usize;
        mctx.regs[0] = std::ptr::from_mut(activation) as libc::c_ulonglong;
        mctx.pc = leave_trapped as *const () as libc::c_ulonglong;
        true
    }
}

/// Gives a signal that is not of compiled code to whoever had it before.
///
/// # Safety
/// The arguments are a handler's own.
unsafe fn pass_on(signal: libc::c_int, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let Some(at) = SIGNALS.iter().position(|s| *s == signal) else {
        return;
    };
    let Some(before) = BEFORE.get().map(|before| &before[at]) else {
        return;
    };
    // SAFETY: what was installed is a handler of the kind its flags say, or
    // the default, which the instruction meets when it runs again.
    unsafe {
        match before.sa_sigaction {
            libc::SIG_DFL | libc::SIG_IGN => {
                libc::sigaction(signal, before, std::ptr::null_mut());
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

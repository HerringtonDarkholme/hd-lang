//! OS-specific runtime primitives: page size, the addresses of C's functions
//! (`c_function`), direct process-address futex wait/wake
//! (`os_wait_u32`/`os_notify`), virtual memory mappings, shared memory
//! backing, and what stops compiled code (`trap.c`). Every other module in
//! `hd_engine` is OS-neutral.
#![allow(unsafe_code)]

use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;

use crate::switch::{Activation, switch_to};
use crate::{Result, Trap};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(all(target_os = "linux", any(target_env = "musl", test)))]
mod static_symbols;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

mod segments;
pub mod tls;

pub use platform::page_size;
pub(crate) use platform::{
    Map, SharedBacking, futex_wait, futex_wake, prepare_stack, reset_stack_guard,
};
pub(crate) use segments::{Mapping, Segments};

/// What `hd_platform` says: the system in the low byte, and the machine in the
/// next (`lib/std/rt/sys.hd`).
const PLATFORM: u32 = (if cfg!(target_os = "linux") {
    1
} else if cfg!(target_os = "macos") {
    2
} else {
    3
}) | (if cfg!(target_arch = "x86_64") { 1 } else { 2 }) << 8;

/// No object that is counted lies below this address (`lib/std/rt/sys.hd`), so code
/// takes what does for static data by one comparison (`selfhost/src/low/counted.hd`).
/// [`Map::reserve_low`], [`Map::from_bytes`] and [`Map::file_range`] take a place below
/// it where the system has one. A count of static data above it is slower, and no less
/// right.
///
/// Prior art: the range that .NET's write barrier compares with
/// (`g_lowest_address`), and `mimalloc`, which asks for its memory from 2 TiB on.
pub const HEAP_START: usize = 1 << 36;

extern "C" fn hd_platform() -> u32 {
    PLATFORM
}

/// The environment as C has it, whose own name is no function (`environ`).
#[cfg(unix)]
#[allow(unsafe_code)]
extern "C" fn hd_environ() -> *const *const std::ffi::c_char {
    unsafe extern "C" {
        static environ: *const *const std::ffi::c_char;
    }
    // SAFETY: C's library sets it before any code runs, and nothing changes the
    // environment while a program does.
    unsafe { environ }
}

/// What a call of a function goes to that this system does not have: another
/// system's, which std calls on that one alone.
extern "C" fn no_such_function() -> ! {
    // No unwinding and no lock: this is on the stack of the program.
    std::process::abort()
}

/// The address of C's function `name`, as the system's linker knows it, or of one
/// that stops the process if it knows none. `hd_platform` and `hd_segment` are the
/// engine's own. Those of QBE and `hd_sha256` are in an engine that compiles, for hd's
/// own program (`selfhost/src/native/{qbe,sha256}.hd`).
///
/// cost: one lookup by name in the libraries that the process has, or in a list of
/// some forty names where those are part of a static executable.
pub(crate) fn c_function(name: &str) -> usize {
    if name == "hd_platform" {
        return hd_platform as *const () as usize;
    }
    #[cfg(unix)]
    if name == "hd_environ" {
        return hd_environ as *const () as usize;
    }
    if name == "hd_segment" {
        return segments::hd_segment as *const () as usize;
    }
    #[cfg(feature = "compiler")]
    {
        unsafe extern "C" {
            // `sha256.c`
            fn hd_sha256(state: *mut u32, data: *const u8, blocks: u64) -> u32;
        }
        if name == "hd_sha256" {
            return hd_sha256 as *const () as usize;
        }
        if let Some(address) = crate::compile::qbe::function(name) {
            return address;
        }
    }
    if let Some(address) = tls::function(name) {
        return address;
    }
    #[cfg(target_env = "musl")]
    if let Some(address) = static_symbols::address(name) {
        return address;
    }
    std::ffi::CString::new(name)
        .ok()
        .and_then(|name| platform::symbol(&name))
        .unwrap_or(no_such_function as *const () as usize)
}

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

impl Map {
    /// Has `change` write `length` bytes at `from`, and leaves their pages to read
    /// alone. No other thread has the mapping yet.
    pub fn patch(
        &self,
        from: usize,
        length: usize,
        change: impl FnOnce(&mut [u8]) -> Result<()>,
    ) -> Result<()> {
        self.protect(from, length, Protect::ReadWrite)?;
        let done = self.written(|| {
            // SAFETY: `protect` takes no range past the mapping, and who made this one
            // has it alone.
            change(unsafe { std::slice::from_raw_parts_mut(self.first().add(from), length) })
        });
        self.protect(from, length, Protect::ReadOnly)?;
        done
    }
}

/// Waits while `*addr == expected`, in the kernel's own table of addresses: what
/// std's `os_notify` wakes (`lib/std/rt/sys.hd`), so the two must ask the system
/// alike. It may end for nothing.
///
/// Returns [`Trap::NullReference`] if `addr` is null or
/// [`Trap::HeapMisaligned`] if `addr` is not 4-byte aligned.
///
/// # Safety
/// When non-null and 4-byte aligned, `addr` must point to a live, readable
/// [`AtomicU32`] for the entire duration of the wait.
pub unsafe fn os_wait_u32(addr: *const AtomicU32, expected: u32) -> Result<()> {
    valid_wait(addr)?;
    // SAFETY: `addr` is non-null, 4-byte aligned, and guaranteed live by caller.
    platform::address_wait(unsafe { &*addr }, expected);
    Ok(())
}

/// Wakes all threads that wait on `addr` by [`os_wait_u32`] or in std.
///
/// Returns [`Trap::NullReference`] if `addr` is null or
/// [`Trap::HeapMisaligned`] if `addr` is not 4-byte aligned.
pub fn os_notify(addr: *const AtomicU32) -> Result<()> {
    valid_wait(addr)?;
    platform::address_wake(addr);
    Ok(())
}

fn valid_wait(addr: *const AtomicU32) -> Result<()> {
    if addr.is_null() {
        return Err(Trap::NullReference.into());
    }
    if !(addr as usize).is_multiple_of(align_of::<AtomicU32>()) {
        return Err(Trap::HeapMisaligned.into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// What stops compiled code (`trap.c`)
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn hd_trap_install(leave: usize) -> i32;
    safe fn hd_trap_running() -> *mut *mut Activation;
}

/// Prepares the thread to run compiled code.
pub(crate) fn prepare_traps() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        // SAFETY: the handler leaves alone what is not of a running activation.
        let installed = unsafe { hd_trap_install(switch_to as *const () as usize) };
        assert!(installed != 0, "the system takes no handler of faults");
    });
    #[cfg(unix)]
    SIGNAL_STACK.with(|_| ());
}

/// Says that this thread runs the code of `activation` until the result goes.
///
/// Cost: one call and two stores, for an entry of the code.
pub(crate) struct Running {
    of_thread: *mut *mut Activation,
    before: *mut Activation,
}

impl Running {
    pub fn new(activation: *mut Activation) -> Running {
        let of_thread = hd_trap_running();
        // SAFETY: it is this thread's, which the result does not leave.
        let before = unsafe { of_thread.replace(activation) };
        Running { of_thread, before }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: as in `new`.
        unsafe { self.of_thread.write(self.before) };
    }
}

#[cfg(unix)]
thread_local! {
    static SIGNAL_STACK: SignalStack = SignalStack::new();
}

/// The stack that the thread's signals are handled on, as the program's may be
/// full, unless it has one as large. Windows handles them on the program's
/// (`prepare_stack`).
#[cfg(unix)]
struct SignalStack(Option<Map>);

#[cfg(unix)]
impl SignalStack {
    fn new() -> SignalStack {
        // Room for the signal frames of SVE, on pages of 64 KiB too.
        let size = (64 << 10).max(2 * page_size());
        let mut old = Self::off();
        // SAFETY: it writes `old` alone.
        unsafe { libc::sigaltstack(std::ptr::null(), &raw mut old) };
        if old.ss_flags & libc::SS_DISABLE == 0 && old.ss_size >= size {
            return SignalStack(None);
        }
        let made = Map::reserve(size).and_then(|map| map.open(0, size).map(|()| map));
        let Ok(map) = made else {
            return SignalStack(None);
        };
        let new = libc::stack_t {
            ss_sp: map.first().cast(),
            ss_flags: 0,
            ss_size: size,
        };
        // SAFETY: the stack stays mapped until the thread ends (`drop`).
        unsafe { libc::sigaltstack(&raw const new, std::ptr::null_mut()) };
        SignalStack(Some(map))
    }

    /// No stack. macOS wants a size that could be one.
    fn off() -> libc::stack_t {
        libc::stack_t {
            ss_sp: std::ptr::null_mut(),
            ss_flags: libc::SS_DISABLE,
            ss_size: 64 << 10,
        }
    }
}

#[cfg(unix)]
impl Drop for SignalStack {
    fn drop(&mut self) {
        if self.0.is_some() {
            let off = Self::off();
            // SAFETY: nothing runs on the stack, which goes after this.
            unsafe { libc::sigaltstack(&raw const off, std::ptr::null_mut()) };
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Code takes an address below `HEAP_START` for static data: the engine, std and the
    /// compiler mean the same one.
    #[test]
    fn the_start_of_the_heap_is_one_number() {
        let said = [
            include_str!("../../../../lib/std/rt/sys.hd"),
            include_str!("../../../../selfhost/src/low/counted.hd"),
        ];
        for text in said {
            let line = (text.lines()).find_map(|line| line.strip_prefix("HEAP_START := "));
            let (_, number) = line.and_then(|line| line.split_once("(0x")).unwrap();
            let digits = number.trim_end_matches(')').replace('_', "");
            assert_eq!(usize::from_str_radix(&digits, 16).unwrap(), HEAP_START);
        }
    }

    /// Images lie below it, next to others.
    #[test]
    fn an_image_lies_below_the_heap() {
        let maps: Vec<Map> = (0..64)
            .map(|k| Map::from_bytes(&vec![k; 5000]).unwrap())
            .collect();
        for (k, map) in maps.iter().enumerate() {
            assert!(map.first() as usize + map.length() <= HEAP_START);
            // SAFETY: the mapping has 5,000 bytes.
            assert_eq!(unsafe { *map.first().add(4999) } as usize, k);
        }
        let data = Map::reserve_low(1 << 20).unwrap();
        assert!(data.first() as usize + data.length() <= HEAP_START);
    }
}

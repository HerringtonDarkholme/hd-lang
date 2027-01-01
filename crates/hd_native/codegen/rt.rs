//! What a translated stage runs on: its two memories, its calls out, and
//! the instructions that are no operator of Rust's (`translate.rs`).
//!
//! The stages' parts are above it and below `hd_native`, so
//! `codegen/main.rs` compiles it.

use std::fmt::Write as _;

/// Who serves an instance's calls: the stage's host trait
/// (`selfhost/src/host.hd`).
pub trait Host {
    /// The length of the answer to `request`, once there is one: it waits
    /// for the next job here.
    fn ask(&mut self, request: &[u8]) -> Result<usize, String>;
    /// Fills `into` with the last answer.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String>;
    /// Takes column `tag` of the running job.
    fn give(&mut self, tag: u32, column: &[u8]) -> Result<(), String>;
    /// The key of the instance's maps.
    fn hash_seed(&mut self) -> u64;
}

/// The two results of a function.
#[repr(C)]
pub struct Two<A, B>(pub A, pub B);

/// An entry of a stage, of the heap's address and a number.
///
/// On x86-64 it has the calls of its System V ABI on Windows too, for which
/// [`enter`] has to keep six registers alone, and `rustc` the others that
/// Windows wants kept.
#[cfg(target_arch = "x86_64")]
pub type Entry = unsafe extern "sysv64" fn(*mut u8, u32) -> u32;
#[cfg(not(target_arch = "x86_64"))]
pub type Entry = unsafe extern "C" fn(*mut u8, u32) -> u32;

/// Defines the [`Entry`] `$name`.
#[cfg(target_arch = "x86_64")]
#[macro_export]
macro_rules! entry {
    ($name:ident, |$heap:ident, $number:pat_param| $body:expr) => {
        unsafe extern "sysv64" fn $name($heap: *mut u8, $number: u32) -> u32 {
            unsafe { $body }
        }
    };
}
#[cfg(not(target_arch = "x86_64"))]
#[macro_export]
macro_rules! entry {
    ($name:ident, |$heap:ident, $number:pat_param| $body:expr) => {
        unsafe extern "C" fn $name($heap: *mut u8, $number: u32) -> u32 {
            unsafe { $body }
        }
    };
}

/// A translated stage.
pub struct Stage {
    pub name: &'static str,
    /// The size of its context: a [`Base`], and its globals. It ends where the
    /// heap starts, whose address each function below takes. So one register
    /// reaches both, and the compiler sees that a store in the heap changes no
    /// global.
    pub context: usize,
    /// How many pages each memory starts with.
    pub pages: [u32; 2],
    /// Bytes of the heap at its start, by their address.
    pub data: &'static [(u32, &'static [u8])],
    /// Gives the globals of a zeroed context their first values.
    pub start: unsafe fn(*mut u8),
    pub init: Entry,
    /// Runs a task, of which 0 is `main`, and gives its status.
    pub poll: Entry,
}

/// What each stage's context has first.
#[repr(C)]
pub struct Base {
    pub heap: *mut u8,
    pub exchange: *mut u8,
    /// How many pages each memory has, by its index.
    pub pages: [u32; 2],
    /// How many bytes each memory has from its start that an instance before
    /// this one may have written.
    pub used: [usize; 2],
    /// Whether the heap has not grown yet.
    pub fresh: bool,
    pub host: *mut dyn Host,
    /// Makes `length` bytes at an address usable, or says that it cannot.
    pub commit: fn(*mut u8, usize) -> bool,
    /// What the stage wrote to standard error.
    pub error: String,
    /// Why the stage stopped before its end.
    pub stopped: Option<String>,
    /// The stack of the [`enter`] that runs the stage.
    pub back: usize,
}

const PAGE: usize = 1 << 16;
/// The most pages of a memory that a 32-bit address reaches.
const MOST: u32 = 1 << 16;

impl Base {
    /// `memory.grow`: the pages there were, or `u32::MAX` for no room.
    ///
    /// The heap's first new page is zeroed, and later ones may hold what an
    /// earlier instance wrote. Only the allocator grows the heap
    /// (`lib/std/rt/alloc.hd`): it reads its table's page before it writes it,
    /// that first one, and of no other what it has not written. Its blocks
    /// are never zeroed, as they may have been other blocks before.
    pub extern "C" fn grow(&mut self, more: u32, memory: usize) -> u32 {
        let had = self.pages[memory];
        let Some(now) = had.checked_add(more).filter(|now| *now <= MOST) else {
            return u32::MAX;
        };
        if more == 0 {
            return had;
        }
        let base = if memory == 0 { self.heap } else { self.exchange };
        let (at, end) = (had as usize * PAGE, now as usize * PAGE);
        // SAFETY: the reservation behind each memory holds `MOST` pages.
        let from = unsafe { base.add(at) };
        if !(self.commit)(from, end - at) {
            return u32::MAX;
        }
        if memory == 1 || self.fresh {
            let old = end.min(self.used[memory]).saturating_sub(at);
            // SAFETY: the pages are usable now, and nothing reads them yet.
            unsafe { from.write_bytes(0, old) };
            self.fresh &= memory == 1;
        }
        self.pages[memory] = now;
        had
    }

    /// The `length` bytes of the heap at `at`.
    unsafe fn lent(&self, at: u32, length: u32) -> &'static [u8] {
        unsafe { std::slice::from_raw_parts(self.heap.add(at as usize), length as usize) }
    }

    /// The text that a call left in the exchange buffer.
    unsafe fn text(&self, length: u32) -> String {
        let bytes = unsafe { std::slice::from_raw_parts(self.exchange, length as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Leaves `bytes` in the exchange buffer, and gives how many they are.
    unsafe fn put(&mut self, bytes: &[u8]) -> u32 {
        let had = self.pages[1] as usize * PAGE;
        if bytes.len() > had {
            let more = u32::try_from((bytes.len() - had).div_ceil(PAGE)).unwrap_or(u32::MAX);
            if self.grow(more, 1) == u32::MAX {
                unsafe { stop(self, "no memory for the exchange buffer".to_owned()) }
            }
        }
        unsafe { bytes.as_ptr().copy_to_nonoverlapping(self.exchange, bytes.len()) };
        bytes.len() as u32
    }
}

/// Runs `entry` with `number`, and gives its result or why it stopped.
///
/// A stop goes straight back here ([`stop`]), past the frames of the stage.
/// They own nothing outside the stage's memory, so there is nothing to unwind
/// in them, and the stages have no tables to do it by: for 30,000 functions
/// those were 5% of `hd`. Of `rt.rs` a stop passes only the two conversions of
/// a text's case, whose text it leaks where there is no memory left for it.
///
/// Prior art: Wasmtime left a trap so, by `longjmp`.
///
/// # Safety
/// `c` is the context of a stage's instance, which `entry` is of.
pub unsafe fn run(c: *mut Base, entry: Entry, number: u32) -> Result<u32, String> {
    unsafe {
        let outer = (*c).back;
        let result = enter((*c).heap, number, entry, &raw mut (*c).back);
        (*c).back = outer;
        (*c).stopped.take().map_or(Ok(result), Err)
    }
}

/// Calls `entry(heap, number)`. It leaves the stack in `back`, for [`leave`]
/// to go back to.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "sysv64" fn enter(heap: *mut u8, number: u32, entry: Entry, back: *mut usize) -> u32 {
    std::arch::naked_asm!(
        "push rbp\npush rbx\npush r12\npush r13\npush r14\npush r15",
        // A call starts at a multiple of 16.
        "push rcx",
        "mov [rcx], rsp",
        "call rdx",
        "pop rcx",
        "pop r15\npop r14\npop r13\npop r12\npop rbx\npop rbp",
        "ret",
    )
}

/// Returns from the [`enter`] that left its stack at `back`.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "sysv64" fn leave(back: usize) -> ! {
    std::arch::naked_asm!(
        "mov rsp, rdi",
        "xor eax, eax",
        "pop rcx",
        "pop r15\npop r14\npop r13\npop r12\npop rbx\npop rbp",
        "ret",
    )
}

#[cfg(target_arch = "aarch64")]
macro_rules! restore {
    () => {
        "ldp x19, x20, [sp]
        ldp x21, x22, [sp, 16]
        ldp x23, x24, [sp, 32]
        ldp x25, x26, [sp, 48]
        ldp x27, x28, [sp, 64]
        ldp x29, x30, [sp, 80]
        ldp d8, d9, [sp, 96]
        ldp d10, d11, [sp, 112]
        ldp d12, d13, [sp, 128]
        ldp d14, d15, [sp, 144]
        add sp, sp, 160
        ret"
    };
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn enter(heap: *mut u8, number: u32, entry: Entry, back: *mut usize) -> u32 {
    std::arch::naked_asm!(
        "sub sp, sp, 160
        stp x19, x20, [sp]
        stp x21, x22, [sp, 16]
        stp x23, x24, [sp, 32]
        stp x25, x26, [sp, 48]
        stp x27, x28, [sp, 64]
        stp x29, x30, [sp, 80]
        stp d8, d9, [sp, 96]
        stp d10, d11, [sp, 112]
        stp d12, d13, [sp, 128]
        stp d14, d15, [sp, 144]
        mov x9, sp
        str x9, [x3]
        blr x2",
        restore!(),
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn leave(back: usize) -> ! {
    std::arch::naked_asm!("mov sp, x0", "mov w0, 0", restore!())
}

/// Ends the stage's run, which [`run`] then gives `why` for. The caller owns
/// nothing that is left to drop.
///
/// # Safety
/// The stage of the context `c` runs on this stack, in [`run`].
#[cold]
#[inline(never)]
pub unsafe fn stop(c: *mut Base, why: String) -> ! {
    unsafe {
        (*c).stopped = Some(why);
        leave((*c).back)
    }
}

/// A trap, by what it did. After a panic's `unreachable`, the stage's own
/// report says more.
#[cold]
#[inline(never)]
pub unsafe extern "C" fn trap(c: *mut Base, what: &'static str) -> ! {
    unsafe { stop(c, what.to_owned()) }
}

unsafe fn done<T>(c: *mut Base, result: Result<T, String>) -> T {
    match result {
        Ok(value) => value,
        Err(why) => unsafe { stop(c, why) },
    }
}

/// The imports, by name. The arguments and results of a package's call cross
/// in the exchange buffer as LEB128 (`crates/hd_host/DESIGN.md`
/// §17.3), and a lent list as its address and length.
pub unsafe extern "C" fn import_ask(c: *mut Base, at: u32, length: u32) -> u32 {
    let base = unsafe { &mut *c };
    let mut left = unsafe { done(c, (*base.host).ask(base.lent(at, length))) };
    let (mut bytes, mut count) = ([0u8; 10], 0);
    loop {
        bytes[count] = (left & 127) as u8;
        left >>= 7;
        if left != 0 {
            bytes[count] |= 128;
        }
        count += 1;
        if left == 0 {
            return unsafe { base.put(&bytes[..count]) };
        }
    }
}

pub unsafe extern "C" fn import_answer(c: *mut Base, at: u32, length: u32) {
    let base = unsafe { &mut *c };
    let into = unsafe {
        std::slice::from_raw_parts_mut(base.heap.add(at as usize), length as usize)
    };
    unsafe { done(c, (*base.host).answer(into)) };
}

pub unsafe extern "C" fn import_bytes(c: *mut Base, at: u32, length: u32, _arguments: u32) {
    let column = unsafe { (*c).lent(at, length) };
    let base = unsafe { &mut *c };
    let (mut tag, mut shift, mut at) = (0u32, 0, 0);
    loop {
        let byte = unsafe { *base.exchange.add(at) };
        tag |= u32::from(byte & 127) << shift;
        if byte & 128 == 0 {
            break;
        }
        (shift, at) = (shift + 7, at + 1);
        if shift > 28 {
            unsafe { trap(c, "a column's tag is no 32-bit number") }
        }
    }
    unsafe { done(c, (*base.host).give(tag, column)) };
}

pub unsafe extern "C" fn import_string_lower(c: *mut Base, length: u32) -> u32 {
    unsafe {
        let text = (*c).text(length).to_lowercase();
        (*c).put(text.as_bytes())
    }
}

pub unsafe extern "C" fn import_string_upper(c: *mut Base, length: u32) -> u32 {
    unsafe {
        let text = (*c).text(length).to_uppercase();
        (*c).put(text.as_bytes())
    }
}

pub unsafe extern "C" fn import_hash_seed(c: *mut Base) -> u64 {
    unsafe { (*(*c).host).hash_seed() }
}

/// Whether a path is written as Windows has it.
pub unsafe extern "C" fn import_path_is_windows(_c: *mut Base) -> u32 {
    u32::from(cfg!(windows))
}

/// A panic's report follows on standard error, and then a trap.
pub unsafe extern "C" fn import_panic(_c: *mut Base) {}

pub unsafe extern "C" fn import_stderr(c: *mut Base, length: u32) {
    unsafe {
        let text = (*c).text(length);
        let _ = (*c).error.write_str(&text);
    }
}

/// A slot of the table: a function and the first type equal to its own.
#[derive(Clone, Copy)]
pub struct Slot {
    function: *const (),
    ty: u32,
}

// SAFETY: it is a constant address.
unsafe impl Sync for Slot {}

impl Slot {
    pub const EMPTY: Slot = Slot { function: std::ptr::null(), ty: u32::MAX };

    pub const fn of(function: *const (), ty: u32) -> Slot {
        Slot { function, ty }
    }
}

/// The function in slot `at` of `table`, whose type is `ty`.
#[inline(always)]
pub unsafe fn slot<const N: usize>(
    table: &'static [Slot; N],
    at: u32,
    ty: u32,
    c: *mut Base,
) -> *const () {
    match table.get(at as usize) {
        Some(slot) if slot.ty == ty => slot.function,
        _ => unsafe { trap(c, "it called a slot of the table that has no such function") },
    }
}

const DIVIDED: &str = "it divided by zero, or past the largest number";

macro_rules! divisions {
    ($($name:ident, $bits:ty, $as:ty, $operation:ident;)*) => {$(
        #[inline(always)]
        pub unsafe fn $name(a: $bits, b: $bits, c: *mut Base) -> $bits {
            match (a as $as).$operation(b as $as) {
                Some(value) => value as $bits,
                None => unsafe { trap(c, DIVIDED) },
            }
        }
    )*};
}

divisions! {
    div_u32, u32, u32, checked_div;
    div_i32, u32, i32, checked_div;
    div_u64, u64, u64, checked_div;
    div_i64, u64, i64, checked_div;
    rem_u32, u32, u32, checked_rem;
    rem_u64, u64, u64, checked_rem;
}

/// The remainder of the least number by -1 is 0, where the quotient traps.
#[inline(always)]
pub unsafe fn rem_i32(a: u32, b: u32, c: *mut Base) -> u32 {
    if b == 0 { unsafe { trap(c, DIVIDED) } }
    (a as i32).wrapping_rem(b as i32) as u32
}

#[inline(always)]
pub unsafe fn rem_i64(a: u64, b: u64, c: *mut Base) -> u64 {
    if b == 0 { unsafe { trap(c, DIVIDED) } }
    (a as i64).wrapping_rem(b as i64) as u64
}

/// A 128-bit vector, by its bytes from the lowest address. Its functions are
/// loops over the lanes, which rustc turns into the target's instructions.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct V([u8; 16]);

impl V {
    #[inline(always)]
    pub const fn of(value: u128) -> V {
        V(value.to_le_bytes())
    }
}

macro_rules! lanes {
    ($read:ident, $write:ident, $lane:ty, $count:literal) => {
        #[inline(always)]
        fn $read(v: V) -> [$lane; $count] {
            let mut out = [0; $count];
            for (at, lane) in out.iter_mut().enumerate() {
                let from = at * size_of::<$lane>();
                let mut bytes = [0; size_of::<$lane>()];
                bytes.copy_from_slice(&v.0[from..from + size_of::<$lane>()]);
                *lane = <$lane>::from_le_bytes(bytes);
            }
            out
        }

        #[inline(always)]
        fn $write(lanes: [$lane; $count]) -> V {
            let mut out = [0; 16];
            for (at, lane) in lanes.iter().enumerate() {
                let from = at * size_of::<$lane>();
                out[from..from + size_of::<$lane>()].copy_from_slice(&lane.to_le_bytes());
            }
            V(out)
        }
    };
}

lanes!(u16s, of_u16s, u16, 8);
lanes!(u32s, of_u32s, u32, 4);
lanes!(u64s, of_u64s, u64, 2);

/// Lane-wise functions of two vectors.
macro_rules! lanewise {
    ($($name:ident, $read:expr, $write:expr, |$a:ident, $b:ident| $value:expr;)*) => {$(
        #[inline(always)]
        pub fn $name(a: V, b: V) -> V {
            let (mut out, other) = ($read(a), $read(b));
            for (lane, $b) in out.iter_mut().zip(other) {
                let $a = *lane;
                *lane = $value;
            }
            $write(out)
        }
    )*};
}

lanewise! {
    i8x16_eq, |v: V| v.0, V, |a, b| if a == b { 255 } else { 0 };
    i8x16_ne, |v: V| v.0, V, |a, b| if a != b { 255 } else { 0 };
    i8x16_lt_u, |v: V| v.0, V, |a, b| if a < b { 255 } else { 0 };
    i8x16_lt_s, |v: V| v.0, V, |a, b| if (a as i8) < (b as i8) { 255 } else { 0 };
    i8x16_gt_u, |v: V| v.0, V, |a, b| if a > b { 255 } else { 0 };
    i8x16_gt_s, |v: V| v.0, V, |a, b| if (a as i8) > (b as i8) { 255 } else { 0 };
    i8x16_le_u, |v: V| v.0, V, |a, b| if a <= b { 255 } else { 0 };
    i8x16_le_s, |v: V| v.0, V, |a, b| if (a as i8) <= (b as i8) { 255 } else { 0 };
    i8x16_ge_u, |v: V| v.0, V, |a, b| if a >= b { 255 } else { 0 };
    i8x16_ge_s, |v: V| v.0, V, |a, b| if (a as i8) >= (b as i8) { 255 } else { 0 };
    i16x8_eq, u16s, of_u16s, |a, b| if a == b { u16::MAX } else { 0 };
    i16x8_ne, u16s, of_u16s, |a, b| if a != b { u16::MAX } else { 0 };
    i16x8_lt_u, u16s, of_u16s, |a, b| if a < b { u16::MAX } else { 0 };
    i16x8_lt_s, u16s, of_u16s, |a, b| if (a as i16) < (b as i16) { u16::MAX } else { 0 };
    i16x8_gt_u, u16s, of_u16s, |a, b| if a > b { u16::MAX } else { 0 };
    i16x8_gt_s, u16s, of_u16s, |a, b| if (a as i16) > (b as i16) { u16::MAX } else { 0 };
    i16x8_le_u, u16s, of_u16s, |a, b| if a <= b { u16::MAX } else { 0 };
    i16x8_le_s, u16s, of_u16s, |a, b| if (a as i16) <= (b as i16) { u16::MAX } else { 0 };
    i16x8_ge_u, u16s, of_u16s, |a, b| if a >= b { u16::MAX } else { 0 };
    i16x8_ge_s, u16s, of_u16s, |a, b| if (a as i16) >= (b as i16) { u16::MAX } else { 0 };
    i32x4_eq, u32s, of_u32s, |a, b| if a == b { u32::MAX } else { 0 };
    i32x4_ne, u32s, of_u32s, |a, b| if a != b { u32::MAX } else { 0 };
    i32x4_lt_u, u32s, of_u32s, |a, b| if a < b { u32::MAX } else { 0 };
    i32x4_lt_s, u32s, of_u32s, |a, b| if (a as i32) < (b as i32) { u32::MAX } else { 0 };
    i32x4_gt_u, u32s, of_u32s, |a, b| if a > b { u32::MAX } else { 0 };
    i32x4_gt_s, u32s, of_u32s, |a, b| if (a as i32) > (b as i32) { u32::MAX } else { 0 };
    i32x4_le_u, u32s, of_u32s, |a, b| if a <= b { u32::MAX } else { 0 };
    i32x4_le_s, u32s, of_u32s, |a, b| if (a as i32) <= (b as i32) { u32::MAX } else { 0 };
    i32x4_ge_u, u32s, of_u32s, |a, b| if a >= b { u32::MAX } else { 0 };
    i32x4_ge_s, u32s, of_u32s, |a, b| if (a as i32) >= (b as i32) { u32::MAX } else { 0 };
    i64x2_eq, u64s, of_u64s, |a, b| if a == b { u64::MAX } else { 0 };
    i64x2_ne, u64s, of_u64s, |a, b| if a != b { u64::MAX } else { 0 };
    i64x2_lt_s, u64s, of_u64s, |a, b| if (a as i64) < (b as i64) { u64::MAX } else { 0 };
    i64x2_gt_s, u64s, of_u64s, |a, b| if (a as i64) > (b as i64) { u64::MAX } else { 0 };
    i64x2_le_s, u64s, of_u64s, |a, b| if (a as i64) <= (b as i64) { u64::MAX } else { 0 };
    i64x2_ge_s, u64s, of_u64s, |a, b| if (a as i64) >= (b as i64) { u64::MAX } else { 0 };
    i8x16_add, |v: V| v.0, V, |a, b| a.wrapping_add(b);
    i8x16_sub, |v: V| v.0, V, |a, b| a.wrapping_sub(b);
    i8x16_sub_sat_u, |v: V| v.0, V, |a, b| a.saturating_sub(b);
    i16x8_mul, u16s, of_u16s, |a, b| a.wrapping_mul(b);
    i64x2_add, u64s, of_u64s, |a, b| a.wrapping_add(b);
    i64x2_mul, u64s, of_u64s, |a, b| a.wrapping_mul(b);
    i8x16_add_sat_u, |v: V| v.0, V, |a, b| a.saturating_add(b);
    i8x16_add_sat_s, |v: V| v.0, V, |a, b| (a as i8).saturating_add(b as i8) as u8;
    i8x16_sub_sat_s, |v: V| v.0, V, |a, b| (a as i8).saturating_sub(b as i8) as u8;
    i8x16_min_u, |v: V| v.0, V, |a, b| a.min(b);
    i8x16_min_s, |v: V| v.0, V, |a, b| (a as i8).min(b as i8) as u8;
    i8x16_max_u, |v: V| v.0, V, |a, b| a.max(b);
    i8x16_max_s, |v: V| v.0, V, |a, b| (a as i8).max(b as i8) as u8;
    i16x8_add, u16s, of_u16s, |a, b| a.wrapping_add(b);
    i16x8_sub, u16s, of_u16s, |a, b| a.wrapping_sub(b);
    i16x8_add_sat_u, u16s, of_u16s, |a, b| a.saturating_add(b);
    i16x8_add_sat_s, u16s, of_u16s, |a, b| (a as i16).saturating_add(b as i16) as u16;
    i16x8_sub_sat_u, u16s, of_u16s, |a, b| a.saturating_sub(b);
    i16x8_sub_sat_s, u16s, of_u16s, |a, b| (a as i16).saturating_sub(b as i16) as u16;
    i16x8_min_u, u16s, of_u16s, |a, b| a.min(b);
    i16x8_min_s, u16s, of_u16s, |a, b| (a as i16).min(b as i16) as u16;
    i16x8_max_u, u16s, of_u16s, |a, b| a.max(b);
    i16x8_max_s, u16s, of_u16s, |a, b| (a as i16).max(b as i16) as u16;
    i32x4_add, u32s, of_u32s, |a, b| a.wrapping_add(b);
    i32x4_sub, u32s, of_u32s, |a, b| a.wrapping_sub(b);
    i32x4_mul, u32s, of_u32s, |a, b| a.wrapping_mul(b);
    i32x4_min_u, u32s, of_u32s, |a, b| a.min(b);
    i32x4_min_s, u32s, of_u32s, |a, b| (a as i32).min(b as i32) as u32;
    i32x4_max_u, u32s, of_u32s, |a, b| a.max(b);
    i32x4_max_s, u32s, of_u32s, |a, b| (a as i32).max(b as i32) as u32;
    i64x2_sub, u64s, of_u64s, |a, b| a.wrapping_sub(b);
    and_not, u64s, of_u64s, |a, b| a & !b;
    and, u64s, of_u64s, |a, b| a & b;
    or, u64s, of_u64s, |a, b| a | b;
    xor, u64s, of_u64s, |a, b| a ^ b;
}

#[inline(always)]
pub fn select(a: V, b: V, by: V) -> V {
    or(and(a, by), and(b, xor(by, V([255; 16]))))
}

#[inline(always)]
pub fn i8x16_splat(a: u32) -> V {
    V([a as u8; 16])
}

#[inline(always)]
pub fn i32x4_splat(a: u32) -> V {
    of_u32s([a; 4])
}

#[inline(always)]
pub fn i64x2_splat(a: u64) -> V {
    of_u64s([a; 2])
}

/// `a` in the first lane, and zero in the rest.
#[inline(always)]
pub fn low(a: impl Into<u128>) -> V {
    V::of(a.into())
}

#[inline(always)]
pub fn i32x4_lane(a: V, lane: usize) -> u32 {
    u32s(a)[lane]
}

#[inline(always)]
pub fn i64x2_lane(a: V, lane: usize) -> u64 {
    u64s(a)[lane]
}

#[inline(always)]
pub fn i8x16_shr_u(a: V, by: u32) -> V {
    V(a.0.map(|lane| lane >> (by & 7)))
}

#[inline(always)]
pub fn i16x8_splat(a: u32) -> V {
    of_u16s([a as u16; 8])
}

#[inline(always)]
pub fn i16x8_shl(a: V, by: u32) -> V {
    of_u16s(u16s(a).map(|lane| lane << (by & 15)))
}

#[inline(always)]
pub fn i16x8_shr_u(a: V, by: u32) -> V {
    of_u16s(u16s(a).map(|lane| lane >> (by & 15)))
}

#[inline(always)]
pub fn i32x4_shr_u(a: V, by: u32) -> V {
    of_u32s(u32s(a).map(|lane| lane >> (by & 31)))
}

/// Each two neighbors' signed products, added.
#[inline(always)]
pub fn i32x4_dot_i16x8_s(a: V, b: V) -> V {
    let (a, b) = (u16s(a), u16s(b));
    let product = |at: usize| i32::from(a[at] as i16) * i32::from(b[at] as i16);
    of_u32s([0, 2, 4, 6].map(|at| product(at).wrapping_add(product(at + 1)) as u32))
}

#[inline(always)]
pub fn i64x2_shr_u(a: V, by: u32) -> V {
    of_u64s(u64s(a).map(|lane| lane >> (by & 63)))
}

#[inline(always)]
pub fn i8x16_all(a: V) -> u32 {
    u32::from(a.0.iter().all(|lane| *lane != 0))
}

#[inline(always)]
pub fn i32x4_all(a: V) -> u32 {
    u32::from(u32s(a).iter().all(|lane| *lane != 0))
}

#[inline(always)]
pub fn any(a: V) -> u32 {
    u32::from(u64s(a) != [0; 2])
}

/// The top bit of each lane, from the first in bit 0. The multiplication
/// gathers the eight of a half in its top byte: a product of the eight powers
/// of 2 at steps of 7 that no two of them carry into.
#[inline(always)]
pub fn i8x16_bitmask_of_any_target(a: V) -> u32 {
    let half = |lanes: u64| {
        (((lanes >> 7) & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080) >> 56) as u32
    };
    let [low, high] = u64s(a);
    half(low) | half(high) << 8
}

#[cfg(not(target_arch = "x86_64"))]
pub use i8x16_bitmask_of_any_target as i8x16_bitmask;

/// The same in one instruction, which rustc does not find in the other.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn i8x16_bitmask(a: V) -> u32 {
    use std::arch::x86_64::{__m128i, _mm_movemask_epi8};
    // SAFETY: every x86-64 processor has SSE2, and the two types have one
    // layout.
    unsafe { _mm_movemask_epi8(std::mem::transmute::<V, __m128i>(a)) as u32 }
}

/// The same of 2-byte lanes, by the same multiplication with four powers of 2
/// at steps of 15.
#[inline(always)]
pub fn i16x8_bitmask(a: V) -> u32 {
    let half = |lanes: u64| {
        (((lanes >> 15) & 0x0001_0001_0001_0001).wrapping_mul(0x1000_2000_4000_8000) >> 60) as u32
    };
    let [low, high] = u64s(a);
    half(low) | half(high) << 4
}

#[inline(always)]
pub fn i32x4_bitmask(a: V) -> u32 {
    let [a, b, c, d] = u32s(a);
    a >> 31 | b >> 31 << 1 | c >> 31 << 2 | d >> 31 << 3
}

#[inline(always)]
pub fn i64x2_bitmask(a: V) -> u32 {
    let [a, b] = u64s(a);
    (a >> 63 | b >> 63 << 1) as u32
}

#[inline(always)]
pub fn i8x16_lane_u(a: V, lane: usize) -> u32 {
    u32::from(a.0[lane])
}

#[inline(always)]
pub fn i8x16_lane_s(a: V, lane: usize) -> u32 {
    i32::from(a.0[lane] as i8) as u32
}

#[inline(always)]
pub fn i16x8_lane_u(a: V, lane: usize) -> u32 {
    u32::from(u16s(a)[lane])
}

#[inline(always)]
pub fn i16x8_lane_s(a: V, lane: usize) -> u32 {
    i32::from(u16s(a)[lane] as i16) as u32
}

#[inline(always)]
pub fn i8x16_with(a: V, by: u32, lane: usize) -> V {
    let mut lanes = a.0;
    lanes[lane] = by as u8;
    V(lanes)
}

#[inline(always)]
pub fn i16x8_with(a: V, by: u32, lane: usize) -> V {
    let mut lanes = u16s(a);
    lanes[lane] = by as u16;
    of_u16s(lanes)
}

#[inline(always)]
pub fn i32x4_with(a: V, by: u32, lane: usize) -> V {
    let mut lanes = u32s(a);
    lanes[lane] = by;
    of_u32s(lanes)
}

#[inline(always)]
pub fn i64x2_with(a: V, by: u64, lane: usize) -> V {
    let mut lanes = u64s(a);
    lanes[lane] = by;
    of_u64s(lanes)
}

#[inline(always)]
pub fn i16x8_all(a: V) -> u32 {
    u32::from(u16s(a).iter().all(|lane| *lane != 0))
}

#[inline(always)]
pub fn i64x2_all(a: V) -> u32 {
    u32::from(u64s(a).iter().all(|lane| *lane != 0))
}

#[inline(always)]
pub fn i8x16_neg(a: V) -> V {
    V(a.0.map(u8::wrapping_neg))
}

#[inline(always)]
pub fn i8x16_abs(a: V) -> V {
    V(a.0.map(|lane| (lane as i8).unsigned_abs()))
}

#[inline(always)]
pub fn i8x16_shl(a: V, by: u32) -> V {
    V(a.0.map(|lane| lane << (by & 7)))
}

#[inline(always)]
pub fn i8x16_shr_s(a: V, by: u32) -> V {
    V(a.0.map(|lane| ((lane as i8) >> (by & 7)) as u8))
}

#[inline(always)]
pub fn i16x8_neg(a: V) -> V {
    of_u16s(u16s(a).map(u16::wrapping_neg))
}

#[inline(always)]
pub fn i16x8_abs(a: V) -> V {
    of_u16s(u16s(a).map(|lane| (lane as i16).unsigned_abs()))
}

#[inline(always)]
pub fn i16x8_shr_s(a: V, by: u32) -> V {
    of_u16s(u16s(a).map(|lane| ((lane as i16) >> (by & 15)) as u16))
}

#[inline(always)]
pub fn i32x4_neg(a: V) -> V {
    of_u32s(u32s(a).map(u32::wrapping_neg))
}

#[inline(always)]
pub fn i32x4_abs(a: V) -> V {
    of_u32s(u32s(a).map(|lane| (lane as i32).unsigned_abs()))
}

#[inline(always)]
pub fn i32x4_shl(a: V, by: u32) -> V {
    of_u32s(u32s(a).map(|lane| lane << (by & 31)))
}

#[inline(always)]
pub fn i32x4_shr_s(a: V, by: u32) -> V {
    of_u32s(u32s(a).map(|lane| ((lane as i32) >> (by & 31)) as u32))
}

#[inline(always)]
pub fn i64x2_neg(a: V) -> V {
    of_u64s(u64s(a).map(u64::wrapping_neg))
}

#[inline(always)]
pub fn i64x2_abs(a: V) -> V {
    of_u64s(u64s(a).map(|lane| (lane as i64).unsigned_abs()))
}

#[inline(always)]
pub fn i64x2_shl(a: V, by: u32) -> V {
    of_u64s(u64s(a).map(|lane| lane << (by & 63)))
}

#[inline(always)]
pub fn i64x2_shr_s(a: V, by: u32) -> V {
    of_u64s(u64s(a).map(|lane| ((lane as i64) >> (by & 63)) as u64))
}

#[inline(always)]
pub fn not(a: V) -> V {
    of_u64s(u64s(a).map(|lane| !lane))
}

#[inline(always)]
pub fn i16x8_extend_low_s(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| lanes[at] as i8 as i16 as u16))
}

#[inline(always)]
pub fn i16x8_extend_low_u(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| u16::from(lanes[at])))
}

#[inline(always)]
pub fn i16x8_extend_high_s(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| lanes[at + 8] as i8 as i16 as u16))
}

#[inline(always)]
pub fn i16x8_extend_high_u(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| u16::from(lanes[at + 8])))
}

#[inline(always)]
pub fn i16x8_pairs_s(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| (i16::from(lanes[2 * at] as i8) + i16::from(lanes[2 * at + 1] as i8)) as u16))
}

#[inline(always)]
pub fn i16x8_pairs_u(a: V) -> V {
    let lanes = a.0;
    of_u16s(std::array::from_fn(|at| u16::from(lanes[2 * at]) + u16::from(lanes[2 * at + 1])))
}

#[inline(always)]
pub fn i32x4_extend_low_s(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| lanes[at] as i16 as i32 as u32))
}

#[inline(always)]
pub fn i32x4_extend_low_u(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| u32::from(lanes[at])))
}

#[inline(always)]
pub fn i32x4_extend_high_s(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| lanes[at + 4] as i16 as i32 as u32))
}

#[inline(always)]
pub fn i32x4_extend_high_u(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| u32::from(lanes[at + 4])))
}

#[inline(always)]
pub fn i32x4_pairs_s(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| (i32::from(lanes[2 * at] as i16) + i32::from(lanes[2 * at + 1] as i16)) as u32))
}

#[inline(always)]
pub fn i32x4_pairs_u(a: V) -> V {
    let lanes = u16s(a);
    of_u32s(std::array::from_fn(|at| u32::from(lanes[2 * at]) + u32::from(lanes[2 * at + 1])))
}

#[inline(always)]
pub fn i64x2_extend_low_s(a: V) -> V {
    let lanes = u32s(a);
    of_u64s(std::array::from_fn(|at| lanes[at] as i32 as i64 as u64))
}

#[inline(always)]
pub fn i64x2_extend_low_u(a: V) -> V {
    let lanes = u32s(a);
    of_u64s(std::array::from_fn(|at| u64::from(lanes[at])))
}

#[inline(always)]
pub fn i64x2_extend_high_s(a: V) -> V {
    let lanes = u32s(a);
    of_u64s(std::array::from_fn(|at| lanes[at + 2] as i32 as i64 as u64))
}

#[inline(always)]
pub fn i64x2_extend_high_u(a: V) -> V {
    let lanes = u32s(a);
    of_u64s(std::array::from_fn(|at| u64::from(lanes[at + 2])))
}

/// The lanes of `a`, then those of `b`, each the nearest `i8`.
#[inline(always)]
pub fn i8x16_narrow_s(a: V, b: V) -> V {
    let (a, b) = (u16s(a), u16s(b));
    let near = |lane: u16| (lane as i16).clamp(i16::from(i8::MIN), i16::from(i8::MAX)) as i8 as u8;
    V(std::array::from_fn(|at| near(if at < 8 { a[at] } else { b[at - 8] })))
}

/// The lanes of `a`, then those of `b`, each the nearest `u8`.
#[inline(always)]
pub fn i8x16_narrow_u(a: V, b: V) -> V {
    let (a, b) = (u16s(a), u16s(b));
    let near = |lane: u16| (lane as i16).clamp(i16::from(u8::MIN), i16::from(u8::MAX)) as u8;
    V(std::array::from_fn(|at| near(if at < 8 { a[at] } else { b[at - 8] })))
}

/// The lanes of `a`, then those of `b`, each the nearest `i16`.
#[inline(always)]
pub fn i16x8_narrow_s(a: V, b: V) -> V {
    let (a, b) = (u32s(a), u32s(b));
    let near = |lane: u32| (lane as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16;
    of_u16s(std::array::from_fn(|at| near(if at < 4 { a[at] } else { b[at - 4] })))
}

/// The lanes of `a`, then those of `b`, each the nearest `u16`.
#[inline(always)]
pub fn i16x8_narrow_u(a: V, b: V) -> V {
    let (a, b) = (u32s(a), u32s(b));
    let near = |lane: u32| (lane as i32).clamp(i32::from(u16::MIN), i32::from(u16::MAX)) as u16;
    of_u16s(std::array::from_fn(|at| near(if at < 4 { a[at] } else { b[at - 4] })))
}

#[inline(always)]
pub fn swizzle(a: V, by: V) -> V {
    V(by.0.map(|at| if at < 16 { a.0[at as usize] } else { 0 }))
}

#[inline(always)]
pub fn shuffle(a: V, b: V, lanes: [u8; 16]) -> V {
    V(lanes.map(|at| if at < 16 { a.0[at as usize] } else { b.0[at as usize - 16] }))
}

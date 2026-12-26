//! What a translated stage runs on: its two memories, its calls out, and
//! the instructions that are no operator of Rust's (`translate.rs`).
//!
//! It is compiled with the stage's parts and not with `hd_native`, which the
//! parts are below, so `codegen/main.rs` compiles it. `context.rs` holds the
//! stage's own globals.

use std::fmt::Write as _;

include!(concat!(env!("HD_NATIVE_OUT"), "/context.rs"));

/// A column that a job gives, lent for the call.
pub enum Column<'a> {
    Bytes(&'a [u8]),
    Halves(&'a [u16]),
    Words(&'a [u32]),
}

/// Who serves an instance's calls: the stage's host trait
/// (`selfhost/src/host.hd`).
pub trait Host {
    /// The length of the answer to `request`, once there is one: it waits
    /// for the next job here.
    fn ask(&mut self, request: &[u8]) -> Result<usize, String>;
    /// Fills `into` with the last answer.
    fn answer(&mut self, into: &mut [u8]) -> Result<(), String>;
    /// Takes column `tag` of the running job.
    fn give(&mut self, tag: u32, column: Column<'_>) -> Result<(), String>;
    /// The key of the instance's maps.
    fn hash_seed(&mut self) -> u64;
}

/// Why an instance stopped before its end, as the payload of an unwinding
/// panic, which frees nothing that the instance owns but its stack.
pub struct Stopped(pub String);

/// What every stage has; its globals follow (`C`).
#[repr(C)]
pub struct Base {
    pub heap: *mut u8,
    pub exchange: *mut u8,
    /// How many pages each memory has, by its index.
    pub pages: [u32; 2],
    pub host: *mut dyn Host,
    /// Makes `length` bytes at an address usable, or says that it cannot.
    pub commit: fn(*mut u8, usize) -> bool,
    /// What the stage wrote to standard error.
    pub error: String,
}

const PAGE: usize = 1 << 16;
/// The most pages of a memory that a 32-bit address reaches.
const MOST: u32 = 1 << 16;

impl Base {
    /// `memory.grow`: the pages there were, or `u32::MAX` for no room.
    pub fn grow(&mut self, more: u32, memory: usize) -> u32 {
        let had = self.pages[memory];
        let Some(now) = had.checked_add(more).filter(|now| *now <= MOST) else {
            return u32::MAX;
        };
        let base = if memory == 0 { self.heap } else { self.exchange };
        // SAFETY: the reservation behind each memory holds `MOST` pages.
        let from = unsafe { base.add(had as usize * PAGE) };
        if more != 0 && !(self.commit)(from, more as usize * PAGE) {
            return u32::MAX;
        }
        self.pages[memory] = now;
        had
    }

    /// The `length` bytes of the heap at `at`.
    unsafe fn lent<T>(&self, at: u32, length: u32) -> &'static [T] {
        unsafe { std::slice::from_raw_parts(self.heap.add(at as usize).cast(), length as usize) }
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
                stop("no memory for the exchange buffer");
            }
        }
        unsafe { bytes.as_ptr().copy_to_nonoverlapping(self.exchange, bytes.len()) };
        bytes.len() as u32
    }
}

#[cold]
#[inline(never)]
pub fn stop(why: impl Into<String>) -> ! {
    std::panic::resume_unwind(Box::new(Stopped(why.into())))
}

/// A trap, by what it did. After a panic's `unreachable`, the stage's own
/// report says more.
#[cold]
#[inline(never)]
pub fn trap(what: &'static str) -> ! {
    stop(what)
}

fn done<T>(result: Result<T, String>) -> T {
    result.unwrap_or_else(|why| stop(why))
}

/// The imports, by name. The arguments and results of a package's call cross
/// in the exchange buffer as LEB128 (`crates/hd_run_wasmtime/DESIGN.md`
/// §17.3), and a lent list as its address and length.
pub unsafe fn import_ask(c: *mut C, at: u32, length: u32) -> u32 {
    let base = unsafe { &mut (*c).base };
    let mut left = done(unsafe { (*base.host).ask(base.lent(at, length)) });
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

pub unsafe fn import_answer(c: *mut C, at: u32, length: u32) {
    let base = unsafe { &mut (*c).base };
    let into = unsafe {
        std::slice::from_raw_parts_mut(base.heap.add(at as usize), length as usize)
    };
    done(unsafe { (*base.host).answer(into) });
}

unsafe fn give(c: *mut C, column: Column<'_>) {
    let base = unsafe { &mut (*c).base };
    let (mut tag, mut shift, mut at) = (0u32, 0, 0);
    loop {
        let byte = unsafe { *base.exchange.add(at) };
        tag |= u32::from(byte & 127) << shift;
        if byte & 128 == 0 {
            break;
        }
        (shift, at) = (shift + 7, at + 1);
        if shift > 28 {
            stop("a column's tag is no 32-bit number");
        }
    }
    done(unsafe { (*base.host).give(tag, column) });
}

pub unsafe fn import_bytes(c: *mut C, at: u32, length: u32, _arguments: u32) {
    unsafe { give(c, Column::Bytes((*c).base.lent(at, length))) }
}

pub unsafe fn import_halves(c: *mut C, at: u32, length: u32, _arguments: u32) {
    unsafe { give(c, Column::Halves((*c).base.lent(at, length))) }
}

pub unsafe fn import_words(c: *mut C, at: u32, length: u32, _arguments: u32) {
    unsafe { give(c, Column::Words((*c).base.lent(at, length))) }
}

pub unsafe fn import_string_lower(c: *mut C, length: u32) -> u32 {
    unsafe {
        let text = (*c).base.text(length).to_lowercase();
        (*c).base.put(text.as_bytes())
    }
}

pub unsafe fn import_string_upper(c: *mut C, length: u32) -> u32 {
    unsafe {
        let text = (*c).base.text(length).to_uppercase();
        (*c).base.put(text.as_bytes())
    }
}

pub unsafe fn import_hash_seed(c: *mut C) -> u64 {
    unsafe { (*(*c).base.host).hash_seed() }
}

/// A panic's report follows on standard error, and then a trap.
pub unsafe fn import_panic(_c: *mut C) {}

pub unsafe fn import_stderr(c: *mut C, length: u32) {
    unsafe {
        let text = (*c).base.text(length);
        let _ = (*c).base.error.write_str(&text);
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

unsafe extern "Rust" {
    static hd_front_table: [Slot; SLOTS];
}

/// The function in slot `at`, whose type is `ty`.
#[inline(always)]
pub unsafe fn slot(at: u32, ty: u32) -> *const () {
    match unsafe { hd_front_table.get(at as usize) } {
        Some(slot) if slot.ty == ty => slot.function,
        _ => trap("it called a slot of the table that has no such function"),
    }
}

const DIVIDED: &str = "it divided by zero, or past the largest number";

macro_rules! divisions {
    ($($name:ident, $bits:ty, $as:ty, $operation:ident;)*) => {$(
        #[inline(always)]
        pub fn $name(a: $bits, b: $bits) -> $bits {
            match (a as $as).$operation(b as $as) {
                Some(value) => value as $bits,
                None => trap(DIVIDED),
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
pub fn rem_i32(a: u32, b: u32) -> u32 {
    if b == 0 { trap(DIVIDED) }
    (a as i32).wrapping_rem(b as i32) as u32
}

#[inline(always)]
pub fn rem_i64(a: u64, b: u64) -> u64 {
    if b == 0 { trap(DIVIDED) }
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
    i8x16_add, |v: V| v.0, V, |a, b| a.wrapping_add(b);
    i8x16_sub, |v: V| v.0, V, |a, b| a.wrapping_sub(b);
    i8x16_sub_sat_u, |v: V| v.0, V, |a, b| a.saturating_sub(b);
    i32x4_eq, u32s, of_u32s, |a, b| if a == b { u32::MAX } else { 0 };
    i32x4_le_u, u32s, of_u32s, |a, b| if a <= b { u32::MAX } else { 0 };
    i64x2_eq, u64s, of_u64s, |a, b| if a == b { u64::MAX } else { 0 };
    i64x2_add, u64s, of_u64s, |a, b| a.wrapping_add(b);
    i64x2_mul, u64s, of_u64s, |a, b| a.wrapping_mul(b);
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

#[inline(always)]
pub fn i64x2_lane(a: V, lane: usize) -> u64 {
    u64s(a)[lane]
}

#[inline(always)]
pub fn i8x16_shr_u(a: V, by: u32) -> V {
    V(a.0.map(|lane| lane >> (by & 7)))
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

#[inline(always)]
pub fn swizzle(a: V, by: V) -> V {
    V(by.0.map(|at| if at < 16 { a.0[at as usize] } else { 0 }))
}

#[inline(always)]
pub fn shuffle(a: V, b: V, lanes: [u8; 16]) -> V {
    V(lanes.map(|at| if at < 16 { a.0[at as usize] } else { b.0[at as usize - 16] }))
}

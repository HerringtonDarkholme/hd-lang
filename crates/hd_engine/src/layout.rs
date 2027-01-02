//! Where compiled code finds what is not in the guest's memory: at fixed
//! offsets below the address of the first memory, which one register holds.
//!
//! ```text
//! heap - 2 GiB   nothing, which no access may touch
//! heap - n       modules linked into a store beside its first (`own`)
//! heap - m       the functions that the first calls by number (`Meta::typed`)
//! heap - 64 KiB  the store's own part (`ACTIVATION` to `RESULTS`)
//!                the store's first instance: globals nearest the heap
//! heap           the first memory
//! ```
//!
//! So a global is one access with a constant offset, as Cranelift's code has
//! one off its context pointer, and no second register is taken. An instance's
//! part is at an offset that its code holds: modules that share a memory and
//! so a heap address each have their own ([`Layout::of`]).

use std::sync::atomic::{AtomicI64, Ordering};

use crate::compile::meta::Meta;

/// The addresses below the heap that belong to it.
pub const BELOW: usize = 2 << 30;

/// A 64-bit memory's length is below this, and past it `PAST_64` bytes are
/// reserved too, so that only addresses from here on, and offsets from there
/// on, need a check. Hardware's address space is 2^47 bytes.
pub const REACH_64: u64 = 1 << 38;
pub const PAST_64: u64 = 1 << 32;

/// Where the store's part starts.
pub const STORE: i64 = -(64 << 10);
/// The call from the host that runs (`switch.rs`).
pub const ACTIVATION: i64 = STORE;
/// The code that calls a host function (`switch.rs`).
pub const HOST_CALL: i64 = STORE + 8;
/// The address of the engine's epoch, and the epoch at which code stops.
pub const EPOCH: i64 = STORE + 16;
pub const DEADLINE: i64 = STORE + 24;
/// How many instructions code that counts them ran.
pub const RAN: i64 = STORE + 32;
/// Host reply buffer pointer and byte length (zero-copy native host calls).
pub const REPLY_PTR: i64 = STORE + 40;
pub const REPLY_LEN: i64 = STORE + 48;
/// What code adds the offset of writable static data to (`Statics::base`).
pub const RODATA_BASE: i64 = STORE + 56;
/// The addresses of C's `memmove` and `memset`, which code calls on its own
/// stack.
pub const COPY: i64 = STORE + 64;
pub const FILL: i64 = STORE + 72;
/// The results of a function that no register holds.
pub const RESULTS: i64 = STORE + 1024;
/// The bytes for them: Wasm allows a function 1,000.
pub const RESULTS_SIZE: i64 = 16 << 10;
/// The end of the store's part.
const STORE_END: i64 = RESULTS + RESULTS_SIZE;

/// What code asks of the engine by the way it calls a host function: the
/// number is `REQUEST` and the discriminant. Each argument and the result
/// takes 16 bytes of the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    /// The engine's epoch passed the store's deadline.
    Epoch,
    /// `(instance, memory, pages) -> old pages`
    MemoryGrow,
    /// `(instance, memory, segment, to, from, length)`
    MemoryInit,
    /// `(instance, segment)`
    DataDrop,
    /// `(instance, memory, address, expected, nanoseconds) -> how it ended`
    Wait,
    /// `(instance, memory, address, count) -> woken`
    Notify,
}

pub const EVERY_REQUEST: [Request; 6] = [
    Request::Epoch,
    Request::MemoryGrow,
    Request::MemoryInit,
    Request::DataDrop,
    Request::Wait,
    Request::Notify,
];

/// The first number of a [`Request`]; those of host functions are below.
pub const REQUEST: u64 = 1 << 32;

/// A write at `TRAPS + 16 * code` stops the program with that trap
/// (`trap.rs`). The place is in the heap's guard, so this is one instruction
/// of a cold block, which needs no call and tells the code by the address.
pub const TRAPS: i64 = -(1 << 30) - 4096;

/// The bytes of an entry of a table that only typed code calls through: the
/// function's address (`Meta::typed`).
pub const TYPED_ENTRY: i64 = 8;

/// The offsets of an instance's part, each from the heap's address, as the
/// translation gives them (`selfhost/src/qbe/layout.hd`).
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub places: Box<[i32]>,
    /// The first of `places` for a memory, for a table, and for an imported
    /// function; the globals' are before them.
    pub memories: usize,
    pub tables: usize,
    pub functions: usize,
    start: usize,
    pub first: i64,
    pub end: i64,
}

impl Layout {
    pub fn new(meta: &Meta, places: Box<[i32]>, end: i64) -> Option<Layout> {
        let memories = meta.globals.len();
        let tables = memories + meta.memories.len();
        let functions = tables + meta.tables.len();
        let start = functions + meta.imported_funcs as usize;
        if places.len() != start + 2 {
            return None;
        }
        let first = match meta.typed {
            Some(_) => places[tables],
            None => places[start],
        };
        Some(Layout {
            places,
            memories,
            tables,
            functions,
            start,
            first: first.into(),
            end,
        })
    }

    /// Of a global's value, or its address if it is an import.
    pub fn global(&self, k: usize) -> i64 {
        self.places[k].into()
    }

    /// Of the address of a memory's length in bytes, then its first byte's.
    pub fn memory(&self, k: usize) -> i64 {
        self.places[self.memories + k].into()
    }

    /// Of a table's first entry's address, then its length, or of the first entry
    /// itself if only typed code calls through the table.
    pub fn table(&self, k: usize) -> i64 {
        self.places[self.tables + k].into()
    }

    /// Of an imported function's code address, then the number that the host
    /// knows it by.
    pub fn function(&self, k: usize) -> i64 {
        self.places[self.functions + k].into()
    }

    /// Of the instance's number in its store, then the address of the module's
    /// records.
    pub fn start(&self) -> i64 {
        self.places[self.start].into()
    }

    /// How many parts of the code have a count of their own.
    pub fn counts(&self) -> usize {
        self.places[self.start + 1].cast_unsigned() as usize
    }
}

/// Whether `end` is a place that only this process gave out, so that code
/// for it runs in no other.
pub fn is_beside(end: i64) -> bool {
    end <= BESIDE_END || end >= BESIDE_CONTEXT
}

/// Whether this process gave out `end`, which [`is_beside`].
pub fn is_given(end: i64) -> bool {
    let (heap, context) = (&NEXT, &NEXT_CONTEXT);
    end <= BESIDE_END && end > heap.load(Ordering::Relaxed)
        || end >= BESIDE_CONTEXT && end < context.load(Ordering::Relaxed)
}

/// Where a store's first instance ends if its part is too large for the room
/// above the store's.
const LARGE_END: i64 = STORE;
/// The first place of the modules beside a first one, which has room for 32
/// million functions that it calls by number.
const BESIDE_END: i64 = -(256 << 20);

/// Where the next module of a store goes that is not its first. Two modules
/// of a process never share a place, so any two can be in one store.
static NEXT: AtomicI64 = AtomicI64::new(BESIDE_END);

/// Where in a [`crate::VmCtx`] the parts of the modules that share it start,
/// which is past that of any program, and how long one that they may share is.
pub const BESIDE_CONTEXT: i64 = 256 << 20;
pub const CONTEXT: i64 = 2 << 30;

/// As [`NEXT`], in a `VmCtx`, whose parts go up.
static NEXT_CONTEXT: AtomicI64 = AtomicI64::new(BESIDE_CONTEXT);

/// The next place of a module with so many globals, memories, tables and imported
/// functions, `places`, that shares another's memory: [`end`] of it. `native_mem`
/// says that it has the system's memory.
pub fn beside(native_mem: bool, places: usize) -> Option<i64> {
    // At most 16 bytes for each place.
    let size = i64::try_from(places).ok()?.checked_add(2)?;
    let size = size.checked_mul(16).filter(|&size| size < CONTEXT)?;
    if native_mem {
        let start = NEXT_CONTEXT.fetch_add(size, Ordering::Relaxed);
        return (start + size <= CONTEXT).then_some(start);
    }
    let end = NEXT.fetch_sub(size, Ordering::Relaxed);
    // The heap's guard must stay large enough to be one.
    (end - size > -BELOW.cast_signed() as i64 / 2).then_some(end)
}

/// Where a module's part of the heap ends, or where its part of a `VmCtx`
/// starts if it shares another's, and 0 if it has one of its own.
pub fn end(meta: &Meta) -> Option<i64> {
    let places =
        meta.globals.len() + meta.memories.len() + meta.tables.len() + meta.imported_funcs as usize;
    if meta.is_beside() {
        return beside(meta.native_mem, places);
    }
    if meta.native_mem {
        return Some(0);
    }
    let size = 16 * i64::try_from(places + 2).ok()?;
    let (end, first) = if -size >= STORE_END {
        (0, STORE)
    } else {
        (LARGE_END, LARGE_END - size)
    };
    // The table that only typed code calls through is below both parts, from
    // a multiple of 4096 on.
    let typed = TYPED_ENTRY * i64::from(meta.typed.unwrap_or(0)) + 4096;
    (first - typed > BESIDE_END).then_some(end)
}

//! Where compiled code finds what is not in the guest's memory: at fixed
//! offsets below the address of the first memory, which one register holds.
//!
//! ```text
//! heap - 2 GiB   nothing, which no access may touch
//! heap - n       modules linked into a store beside its first (`own`)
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

use crate::compile::meta::{Extern, Meta};
use crate::types::ValType;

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
/// The address of each function of [`Builtin`].
pub const BUILTINS: i64 = STORE + 64;
/// A function's results after its first, each at 16 bytes' alignment if it
/// is a vector and at 8 if not.
pub const RESULTS: i64 = STORE + 1024;
/// The bytes for them: Wasm allows a function 1,000.
pub const RESULTS_SIZE: i64 = 16 << 10;
/// The end of the store's part.
const STORE_END: i64 = RESULTS + RESULTS_SIZE;

/// A function of the engine that code calls as one of C, on the guest's stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// `(to, from, length)`, as C's `memmove`.
    Copy,
    /// `(to, byte, length)`, as C's `memset`.
    Fill,
    /// `(float) -> integer`: the conversions of a float that no integer
    /// holds, to 32 and 64 bits, signed and not.
    I32S,
    I32U,
    I64S,
    I64U,
    /// `(address, value, expected, kind) -> old value` (`atomic.rs`).
    Atomic,
}

/// Every builtin, in the order of their addresses.
pub const EVERY_BUILTIN: [Builtin; 7] = [
    Builtin::Copy,
    Builtin::Fill,
    Builtin::I32S,
    Builtin::I32U,
    Builtin::I64S,
    Builtin::I64U,
    Builtin::Atomic,
];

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

/// Where each result after a function's first is from [`RESULTS`], and the
/// bytes for all of them.
pub fn results(types: impl IntoIterator<Item = ValType>) -> (Vec<i64>, i64) {
    let mut end = 0;
    let places = types
        .into_iter()
        .map(|ty| {
            let size = if ty == ValType::V128 { 16 } else { 8 };
            let at = end + (end & (size - 1));
            end = at + size;
            at
        })
        .collect();
    (places, end)
}

/// The offsets of an instance's part, each from the heap's address.
#[derive(Clone, Debug)]
pub struct Layout {
    /// A global's value, or its address if it is an import.
    pub globals: Vec<i64>,
    /// The address of a memory's length in bytes, then its first byte's.
    pub memories: Vec<i64>,
    /// A table's first entry's address, then its length.
    pub tables: Vec<i64>,
    /// An imported function's code address, then the number that the host
    /// knows it by.
    pub functions: Vec<i64>,
    /// The first byte of the part, which holds the instance's number in its
    /// store, and the one after the part.
    pub start: i64,
    pub end: i64,
}

/// Whether `end` is a place that only this process gave out, so that code
/// for it runs in no other.
pub fn is_beside(end: i64) -> bool {
    end <= BESIDE_END
}

/// Where a store's first instance ends if its part is too large for the room
/// above the store's.
const LARGE_END: i64 = STORE;
/// The first place of the modules beside a first one.
const BESIDE_END: i64 = -(16 << 20);

/// Where the next module of a store goes that is not its first. Two modules
/// of a process never share a place, so any two can be in one store.
static NEXT: AtomicI64 = AtomicI64::new(BESIDE_END);

impl Layout {
    /// The layout of a module. One that imports the memory of another in its
    /// store has a part of its own, as they share the heap's address. A shared
    /// memory has another address in each store (`memory.rs`).
    pub fn of(meta: &Meta) -> Option<Layout> {
        let beside = meta.imports.iter().any(|import| match import.ty {
            Extern::Memory(k) => !meta.memories[k as usize].is_shared(),
            _ => false,
        });
        let first = Layout::below(meta, 0);
        let size = first.end - first.start;
        if !beside {
            if first.start >= STORE_END {
                return Some(first);
            }
            return (LARGE_END - size > BESIDE_END).then(|| Layout::below(meta, LARGE_END));
        }
        let end = NEXT.fetch_sub(size, Ordering::Relaxed);
        // The heap's guard must stay large enough to be one.
        (end - size > -(BELOW as i64) / 2).then(|| Layout::below(meta, end))
    }

    /// The layout of a module whose part ends at `end`.
    pub fn below(meta: &Meta, end: i64) -> Layout {
        let mut at = end;
        let mut take = |size: i64| {
            at -= size;
            at -= at.rem_euclid(size.min(16));
            at
        };
        let globals = meta.globals.iter().enumerate().map(|(g, ty)| {
            let imported = g < meta.imported_globals as usize;
            take(if !imported && *ty.content() == ValType::V128 { 16 } else { 8 })
        });
        let globals = globals.collect();
        let tables = meta.tables.iter().map(|_| take(16)).collect();
        let memories = meta.memories.iter().map(|_| take(16)).collect();
        let functions = (0..meta.imported_funcs).map(|_| take(16)).collect();
        let start = take(16);
        Layout {
            globals,
            memories,
            tables,
            functions,
            start,
            end,
        }
    }
}

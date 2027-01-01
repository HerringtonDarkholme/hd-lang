//! Why a program stopped.
//!
//! A fault leaves the code with the words that `os/trap.c` noted. What they mean is
//! decided here, outside of the signal handler: for a native program by std's
//! `on_trap` (`lib/std/rt/trap.hd`), which looks the instruction up in the module's
//! table of traps, as Wasmtime's `lookup_trap_code` does.
#![allow(unsafe_code)]

use std::fmt;

use crate::code::module_at;
use crate::compile::meta::Extern;
use crate::layout::{REQUEST, Request, TRAPS};
use crate::store::{ContextBacking, Core};
use crate::switch::{Activation, CALLS, Fault, RETURNED, enter, resume};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Trap {
    /// The first few are in pairs that code picks one of by a condition
    /// (`compile/func.rs`).
    IndirectCallToNull,
    BadSignature,
    IntegerOverflow,
    BadConversionToInteger,
    TableOutOfBounds,
    MemoryOutOfBounds,
    HeapMisaligned,
    IntegerDivisionByZero,
    UnreachableCodeReached,
    StackOverflow,
    Interrupt,
    OutOfFuel,
    AtomicWaitNonSharedMemory,
    NullReference,
    CastFailure,
    ArrayOutOfBounds,
    AllocationTooLarge,
}

const _: () = {
    assert!(Trap::IndirectCallToNull as u64 == 0);
    assert!(Trap::BadSignature as u64 == 1);
    assert!(Trap::IntegerOverflow as u64 == 2);
    assert!(Trap::BadConversionToInteger as u64 == 3);
    assert!(Trap::TableOutOfBounds as u64 == 4);
    assert!(Trap::MemoryOutOfBounds as u64 == 5);
    assert!(Trap::HeapMisaligned as u64 == 6);
    assert!(Trap::IntegerDivisionByZero as u64 == 7);
    assert!(Trap::UnreachableCodeReached as u64 == 8);
    assert!(Trap::StackOverflow as u64 == 9);
    assert!(Trap::Interrupt as u64 == 10);
    assert!(Trap::OutOfFuel as u64 == 11);
    assert!(Trap::AtomicWaitNonSharedMemory as u64 == 12);
    assert!(Trap::NullReference as u64 == 13);
    assert!(Trap::CastFailure as u64 == 14);
    assert!(Trap::ArrayOutOfBounds as u64 == 15);
    assert!(Trap::AllocationTooLarge as u64 == 16);
};

impl Trap {
    /// The trap of a numeric discriminant (`#[repr(u8)]`), in O(1).
    #[must_use]
    pub fn from_code(code: u64) -> Option<Trap> {
        Some(match code {
            0 => Trap::IndirectCallToNull,
            1 => Trap::BadSignature,
            2 => Trap::IntegerOverflow,
            3 => Trap::BadConversionToInteger,
            4 => Trap::TableOutOfBounds,
            5 => Trap::MemoryOutOfBounds,
            6 => Trap::HeapMisaligned,
            7 => Trap::IntegerDivisionByZero,
            8 => Trap::UnreachableCodeReached,
            9 => Trap::StackOverflow,
            10 => Trap::Interrupt,
            11 => Trap::OutOfFuel,
            12 => Trap::AtomicWaitNonSharedMemory,
            13 => Trap::NullReference,
            14 => Trap::CastFailure,
            15 => Trap::ArrayOutOfBounds,
            16 => Trap::AllocationTooLarge,
            _ => return None,
        })
    }
}

/// What the system said of a fault: `os/trap.c` and `lib/std/rt/trap.hd` have the
/// same numbers. Another, 2, is of an access of memory.
const ILLEGAL: u64 = 0;
pub(crate) const DIVIDE: u64 = 1;
const STACK: u64 = 3;

/// The function of a native program, std's, that says which trap a fault is.
const ON_TRAP: &str = "hd.trap";

/// The part of a store's stack that [`ON_TRAP`] runs on, above the one of the
/// program, which may be full and which a backtrace reads.
pub(crate) const ROOM: usize = 16 << 10;

impl Core {
    /// Which trap the code left by that [`crate::switch::enter`] ran with `context`.
    ///
    /// Cost: O(log n) in the traps of the module that stopped, and the instances of
    /// the store to find [`ON_TRAP`].
    pub(crate) fn trapped(&mut self, context: *const u8) -> Trap {
        let asked = self.instances.iter().find_map(|data| {
            let ContextBacking::VmCtx(own) = data.backing else {
                return None;
            };
            match data.module.export(ON_TRAP)? {
                Extern::Func(known) => Some((data.module.clone(), known, own)),
                _ => None,
            }
        });
        let code = match asked {
            Some((module, known, own)) => {
                let (entry, callee) = module.0.entry(known);
                let context = self.vmctxs[own as usize].as_ptr();
                self.ask(entry, callee, context)
            }
            None => {
                // SAFETY: the fault is of this store's code, which it keeps.
                unsafe { in_linear_memory(&self.activation, context as usize) }
            }
        };
        Trap::from_code(code).unwrap_or(Trap::MemoryOutOfBounds)
    }

    /// Runs std's `on_trap` on the fault of the activation, whose code does not go on.
    fn ask(&mut self, entry: *const u8, callee: *const u8, context: *mut u8) -> u64 {
        let Activation {
            low, high, fault, ..
        } = &*self.activation;
        let (low, high) = (*low, *high);
        let Fault {
            kind, address, pc, ..
        } = *fault;
        let module = module_at(pc);
        let (offset, traps) = module.as_ref().map_or((0, &[][..]), |module| {
            (pc - module.0.code_base(), module.0.traps())
        });
        let words = [
            kind as usize,
            address,
            low,
            high,
            offset,
            traps.as_ptr() as usize,
            traps.len(),
        ];
        let mut buffer = words.map(|word| word as u128);
        let activation = &raw mut *self.activation;
        // SAFETY: the function is std's, of an instance of this store. The stack is
        // above the program's, for this alone.
        unsafe {
            (*activation).low = high;
            (*activation).high = high + ROOM;
            let mut left = enter(
                activation,
                high + ROOM,
                entry,
                callee,
                buffer.as_mut_ptr(),
                context,
            );
            // It calls no host function: this is the program's deadline, which passed
            // and which the program does not go on to meet.
            while left == CALLS && (*activation).number == REQUEST + Request::Epoch as u64 {
                (*activation).buffer.write(0);
                left = resume(activation);
            }
            (*activation).low = low;
            (*activation).high = high;
            debug_assert_eq!(left, RETURNED, "std's `on_trap` stopped");
            if left == RETURNED {
                buffer[0] as u64
            } else {
                Trap::UnreachableCodeReached as u64
            }
        }
    }
}

/// The trap of a fault in code for a linear memory at `heap`. Its compiler is no
/// hd program, and its code names the trap: by the address that it writes to
/// (`layout::TRAPS`), or by the instruction.
///
/// # Safety
/// The code that stopped is still mapped.
unsafe fn in_linear_memory(activation: &Activation, heap: usize) -> u64 {
    let fault = &activation.fault;
    match fault.kind {
        // SAFETY: the caller's promise.
        ILLEGAL | DIVIDE => return unsafe { crate::arch::named_trap(fault) },
        STACK => return Trap::StackOverflow as u64,
        _ => {}
    }
    let from = fault.address.wrapping_sub(heap).cast_signed() as i64 - TRAPS;
    if (0..256 * 16).contains(&from) {
        return from.cast_unsigned() / 16;
    }
    if (activation.low..activation.high).contains(&fault.address) {
        return Trap::StackOverflow as u64;
    }
    Trap::MemoryOutOfBounds as u64
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Trap::IndirectCallToNull => "uninitialized element",
            Trap::BadSignature => "indirect call type mismatch",
            Trap::IntegerOverflow => "integer overflow",
            Trap::BadConversionToInteger => "invalid conversion to integer",
            Trap::TableOutOfBounds => "undefined element: out of bounds table access",
            Trap::MemoryOutOfBounds => "out of bounds memory access",
            Trap::HeapMisaligned => "unaligned atomic",
            Trap::IntegerDivisionByZero => "integer divide by zero",
            Trap::UnreachableCodeReached => "wasm `unreachable` instruction executed",
            Trap::StackOverflow => "call stack exhausted",
            Trap::Interrupt => "interrupt",
            Trap::OutOfFuel => "all fuel consumed by WebAssembly",
            Trap::AtomicWaitNonSharedMemory => "atomic wait on non-shared memory",
            Trap::NullReference => "null reference",
            Trap::CastFailure => "cast failure",
            Trap::ArrayOutOfBounds => "out of bounds array access",
            Trap::AllocationTooLarge => "allocation size too large",
        })
    }
}

impl std::error::Error for Trap {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trap_from_code_covers_every_variant() {
        let all = [
            Trap::IndirectCallToNull,
            Trap::BadSignature,
            Trap::IntegerOverflow,
            Trap::BadConversionToInteger,
            Trap::TableOutOfBounds,
            Trap::MemoryOutOfBounds,
            Trap::HeapMisaligned,
            Trap::IntegerDivisionByZero,
            Trap::UnreachableCodeReached,
            Trap::StackOverflow,
            Trap::Interrupt,
            Trap::OutOfFuel,
            Trap::AtomicWaitNonSharedMemory,
            Trap::NullReference,
            Trap::CastFailure,
            Trap::ArrayOutOfBounds,
            Trap::AllocationTooLarge,
        ];
        for trap in all {
            assert_eq!(Trap::from_code(trap as u64), Some(trap));
        }
        assert_eq!(Trap::from_code(all.len() as u64), None);
        assert_eq!(Trap::from_code(u64::MAX), None);
    }
}

//! Why a program stopped, named as Wasmtime names it.

use std::fmt;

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

impl Trap {
    /// The trap of a code, of those that compiled code or its host's signal
    /// handler can meet.
    pub(crate) fn from_code(code: u64) -> Option<Trap> {
        [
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
        ]
        .into_iter()
        .find(|trap| *trap as u64 == code)
    }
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

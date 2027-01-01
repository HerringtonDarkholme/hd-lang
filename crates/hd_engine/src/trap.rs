//! Why a program stopped, plus PC-indexed trap tables for hardware trap
//! decoding (`ud2` on x86-64).
//!
//! Prior art: Wasmtime/Cranelift's `TrapTable` — a sorted `(pc_offset, trap)`
//! slice queried with O(log n) binary search only on the cold trap path.

use std::fmt;

use hd_base::SliceSort as _;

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

/// Sentinel placed in `Activation::trap` by an x86-64 `SIGILL` /
/// `EXCEPTION_ILLEGAL_INSTRUCTION` handler when `rip` lies outside the
/// activation's cached module code range (for example, a direct cross-module
/// call on a shared heap), deferring `module_at(rip)` lookup until execution
/// leaves signal context.
pub(crate) const TRAP_LOOKUP_SIGILL: u64 = u64::MAX;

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

/// Sorted `(pc_offset, trap_code)` table for PC-indexed hardware trap decoding.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrapTable(Box<[(u32, u8)]>);

impl TrapTable {
    /// Builds a sorted trap table from `(pc_offset, trap_code)` pairs.
    ///
    /// Cost: O(n log n) sort (linear when already sorted).
    #[must_use]
    pub fn new(mut entries: Vec<(u32, u8)>) -> TrapTable {
        entries.sort_stable_by_key(|&(offset, _)| offset);
        TrapTable(entries.into_boxed_slice())
    }

    /// Wraps an already-sorted boxed slice of `(pc_offset, trap_code)` pairs.
    #[must_use]
    pub fn from_sorted(entries: Box<[(u32, u8)]>) -> TrapTable {
        debug_assert!(
            entries.windows(2).all(|w| w[0].0 <= w[1].0),
            "TrapTable entries must be sorted by pc_offset"
        );
        TrapTable(entries)
    }

    /// Looks up the raw trap code at `pc_offset` in O(log n).
    #[must_use]
    pub fn lookup_code(&self, pc_offset: u32) -> Option<u8> {
        lookup_trap_code(&self.0, pc_offset)
    }

    /// Looks up the [`Trap`] at `pc_offset` in O(log n).
    #[must_use]
    pub fn lookup(&self, pc_offset: u32) -> Option<Trap> {
        self.lookup_code(pc_offset)
            .and_then(|code| Trap::from_code(u64::from(code)))
    }

    /// Decodes a `SIGILL` / `ud2` at `pc_offset`, falling back to
    /// [`Trap::UnreachableCodeReached`] when `pc_offset` is absent.
    #[must_use]
    pub fn decode_or_unreachable(&self, pc_offset: u32) -> Trap {
        self.lookup(pc_offset)
            .unwrap_or(Trap::UnreachableCodeReached)
    }

    /// The underlying sorted `(pc_offset, trap_code)` entries.
    #[must_use]
    pub fn entries(&self) -> &[(u32, u8)] {
        &self.0
    }

    /// Consumes the table and returns the sorted boxed slice.
    #[must_use]
    pub fn into_boxed_slice(self) -> Box<[(u32, u8)]> {
        self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Binary-searches a sorted `(pc_offset, trap_code)` slice for an exact match.
///
/// Cost: O(log n), zero allocations.
#[must_use]
pub fn lookup_trap_code(traps: &[(u32, u8)], pc_offset: u32) -> Option<u8> {
    let idx = traps
        .binary_search_by_key(&pc_offset, |&(off, _)| off)
        .ok()?;
    Some(traps[idx].1)
}

/// Binary-searches a mapped image's sorted `[[u8; 4]; 2]` trap-table rows
/// (`[pc_offset_le, trap_code_le]`) for an exact match.
///
/// Lock-free, allocation-free, and async-signal-safe.
/// Cost: O(log n).
pub(crate) fn lookup_trap_rows(rows: &[[[u8; 4]; 2]], pc_offset: u32) -> Option<u64> {
    let idx = rows
        .binary_search_by_key(&pc_offset, |row| u32::from_le_bytes(row[0]))
        .ok()?;
    Some(u64::from(u32::from_le_bytes(rows[idx][1])))
}

/// Lock-free, async-signal-safe PC-indexed trap lookup against an active
/// module's code range and mapped trap-table rows.
///
/// Returns:
/// - the matched trap code when `pc` is within `[code_base .. code_base + code_len)`
///   and found in `rows`;
/// - `Trap::UnreachableCodeReached as u64` when `pc` is within that range and
///   not listed in `rows`;
/// - [`TRAP_LOOKUP_SIGILL`] when `pc` is outside `[code_base .. code_base + code_len)`
///   (deferring cross-module registry lookup until outside signal context).
#[allow(
    dead_code,
    reason = "called by x86-64 SIGILL/VEH trap handler and unit tests"
)]
pub(crate) fn decode_pc_trap(
    pc: usize,
    code_base: usize,
    code_len: usize,
    rows: &[[[u8; 4]; 2]],
) -> u64 {
    if code_len > 0 && pc >= code_base && pc - code_base < code_len {
        if let Ok(offset) = u32::try_from(pc - code_base)
            && let Some(code) = lookup_trap_rows(rows, offset)
        {
            return code;
        }
        return Trap::UnreachableCodeReached as u64;
    }
    TRAP_LOOKUP_SIGILL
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

    #[test]
    fn trap_table_sorts_and_decodes_exact_and_miss() {
        let table = TrapTable::new(vec![
            (64, Trap::NullReference as u8),
            (0, Trap::IntegerDivisionByZero as u8),
            (128, Trap::ArrayOutOfBounds as u8),
            (16, Trap::IntegerOverflow as u8),
            (32, Trap::MemoryOutOfBounds as u8),
        ]);
        // Sorted invariant.
        assert!(table.entries().windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(table.len(), 5);
        assert!(!table.is_empty());

        // Exact matches at boundaries and interior.
        assert_eq!(table.lookup(0), Some(Trap::IntegerDivisionByZero));
        assert_eq!(table.lookup(16), Some(Trap::IntegerOverflow));
        assert_eq!(table.lookup(32), Some(Trap::MemoryOutOfBounds));
        assert_eq!(table.lookup(64), Some(Trap::NullReference));
        assert_eq!(table.lookup(128), Some(Trap::ArrayOutOfBounds));

        // Misses fall back to UnreachableCodeReached.
        for miss in [1, 15, 17, 31, 63, 65, 127, 129, u32::MAX] {
            assert_eq!(table.lookup(miss), None);
            assert_eq!(
                table.decode_or_unreachable(miss),
                Trap::UnreachableCodeReached
            );
        }

        // Empty table always misses to UnreachableCodeReached.
        let empty = TrapTable::default();
        assert!(empty.is_empty());
        assert_eq!(empty.lookup(0), None);
        assert_eq!(empty.decode_or_unreachable(0), Trap::UnreachableCodeReached);
    }

    #[test]
    fn decode_pc_trap_simulates_x86_64_ud2_sigill_lookup() {
        // Synthetic x86-64 code buffer containing `ud2` (0x0F, 0x0B) at offsets
        // 4 (registered: IntegerDivisionByZero), 12 (unregistered), and 20
        // (registered: AllocationTooLarge).
        let mut code = [0x90u8; 32];
        code[4..6].copy_from_slice(&[0x0F, 0x0B]);
        code[12..14].copy_from_slice(&[0x0F, 0x0B]);
        code[20..22].copy_from_slice(&[0x0F, 0x0B]);

        let rows: [[[u8; 4]; 2]; 2] = [
            [
                4u32.to_le_bytes(),
                (Trap::IntegerDivisionByZero as u32).to_le_bytes(),
            ],
            [
                20u32.to_le_bytes(),
                (Trap::AllocationTooLarge as u32).to_le_bytes(),
            ],
        ];
        let base = code.as_ptr() as usize;
        let len = code.len();

        // Registered `ud2` sites decode to their exact trap code.
        assert_eq!(
            decode_pc_trap(base + 4, base, len, &rows),
            Trap::IntegerDivisionByZero as u64
        );
        assert_eq!(
            decode_pc_trap(base + 20, base, len, &rows),
            Trap::AllocationTooLarge as u64
        );
        // Unregistered `ud2` inside active module falls back to UnreachableCodeReached.
        assert_eq!(
            decode_pc_trap(base + 12, base, len, &rows),
            Trap::UnreachableCodeReached as u64
        );
        // Fault outside active module defers to registry lookup outside signal context.
        assert_eq!(
            decode_pc_trap(base + len, base, len, &rows),
            TRAP_LOOKUP_SIGILL
        );
        assert_eq!(
            decode_pc_trap(base.wrapping_sub(4), base, len, &rows),
            TRAP_LOOKUP_SIGILL
        );
    }

    #[test]
    fn trap_table_handles_ten_thousand_entries() {
        let entries: Vec<(u32, u8)> = (0..10_000u32)
            .rev()
            .map(|i| (i * 8, (i % 17) as u8))
            .collect();
        let table = TrapTable::new(entries);
        assert_eq!(table.len(), 10_000);
        for i in [0u32, 1, 500, 4999, 9998, 9999] {
            assert_eq!(table.lookup_code(i * 8), Some((i % 17) as u8));
            assert_eq!(table.lookup_code(i * 8 + 4), None);
        }
    }
}

//! Static data: its symbols' layout, and the address-preserving
//! collection of unreachable immutable static bytes.
//!
//! Code names static data by symbol and offset ([`DataAddr`]) until encoding,
//! as an object file's code does until wasm-ld resolves its
//! `R_WASM_MEMORY_ADDR_*` relocations: [`lay_out`] places each symbol
//! then, and what the optimizer reads of static data it reads through
//! the symbol ([`read`]).
//!
//! Like Binaryen's memory packing, omit initialization ranges instead of
//! moving addresses. Mutable slots and alignment retain their original layout.
//! <https://github.com/WebAssembly/binaryen/blob/main/src/passes/MemoryPacking.cpp>

use crate::module::{DataAddr, DataId, HEAP, PENDING, STATIC_BASE};
use std::ops::Range;
use wasm_encoder::{ConstExpr, DataSection, Encode};

/// One data symbol's definition: its initial bytes and the address words
/// among them, or a slot of zeros the program writes.
pub(crate) struct Datum {
    bytes: Vec<u8>,
    /// Each address word's offset in `bytes` and the address it holds,
    /// which [`lay_out`] writes there.
    pointers: Vec<(u32, DataAddr)>,
    /// A slot's size; `None` for immutable bytes.
    slot: Option<u32>,
    align: u32,
}

impl Datum {
    /// Immutable `bytes` whose words at `pointers` are those addresses.
    pub(crate) fn bytes(bytes: Vec<u8>, align: u32, pointers: Vec<(u32, DataAddr)>) -> Self {
        Self {
            bytes,
            pointers,
            slot: None,
            align: align.max(1),
        }
    }
    /// `size` bytes of zeros, at least one, which the program writes.
    pub(crate) fn slot(size: u32, align: u32) -> Self {
        Self {
            bytes: Vec::new(),
            pointers: Vec::new(),
            slot: Some(size.max(1)),
            align: align.max(1),
        }
    }
}

/// Where [`lay_out`] put the data: its bytes from [`STATIC_BASE`], each
/// symbol's address, the immutable allocations, and the offsets of the
/// address words, which a session extension relocates.
pub(crate) struct Layout {
    pub bytes: Vec<u8>,
    at: Vec<u32>,
    pub chunks: Vec<Chunk>,
    pub pointers: Vec<u32>,
}

impl Layout {
    /// The address `at` names.
    pub(crate) fn resolve(&self, at: DataAddr) -> u32 {
        let base = if at.data == DataId::ABS {
            0
        } else {
            // ruled out: the link places every binding literal code still
            // pushes (`Module::place_literals`), and merges every unit's
            // symbols into the module's, before encoding.
            *crate::emit::required(self.at.get(at.data.0 as usize), "a placed data symbol")
        };
        base.wrapping_add(at.offset)
    }
}

/// Places `data` from [`STATIC_BASE`] in symbol order, each at its
/// alignment, and writes each address word, as wasm-ld lays out its input
/// segments and applies their relocations. Cost: linear in the data.
pub(crate) fn lay_out(data: &[Datum]) -> Layout {
    let mut out = Layout {
        bytes: Vec::new(),
        at: Vec::with_capacity(data.len()),
        chunks: Vec::new(),
        pointers: Vec::new(),
    };
    for d in data {
        let start = out.bytes.len().next_multiple_of(d.align as usize);
        out.bytes.resize(start, 0);
        // ruled out: static data is module bytes, and V8 and wasmtime
        // refuse a module over 1 GiB, so it stays below `PENDING`.
        let at = crate::emit::required(
            u32::try_from(start)
                .ok()
                .filter(|&len| len < PENDING - STATIC_BASE),
            "static data",
        );
        out.at.push(STATIC_BASE + at);
        if let Some(size) = d.slot {
            out.bytes.resize(start + size as usize, 0);
        } else {
            out.bytes.extend_from_slice(&d.bytes);
            if !d.bytes.is_empty() {
                out.chunks.push(Chunk {
                    range: start..out.bytes.len(),
                    live: false,
                });
            }
        }
    }
    for (d, &at) in data.iter().zip(&out.at) {
        for &(offset, target) in &d.pointers {
            let word = (at - STATIC_BASE + offset) as usize;
            let value = out.resolve(target);
            out.bytes[word..word + 4].copy_from_slice(&value.to_le_bytes());
            out.pointers.push(at - STATIC_BASE + offset);
        }
    }
    out
}

/// What [`read`] finds at an address: `len` immutable bytes and the
/// address words among them, by their offsets from the address.
pub struct Read<'a> {
    pub bytes: &'a [u8],
    pub pointers: Vec<(u32, DataAddr)>,
}

/// The `len` bytes at `at` when they lie inside one immutable symbol;
/// mutable slots and padding read as nothing. Cost: the symbol's address
/// words.
#[must_use]
pub(crate) fn read(data: &[Datum], at: DataAddr, len: u32) -> Option<Read<'_>> {
    let d = data.get(at.data.0 as usize).filter(|d| d.slot.is_none())?;
    let start = at.offset as usize;
    let end = start.checked_add(len as usize)?;
    let bytes = d.bytes.get(start..end)?;
    let pointers = (d.pointers.iter())
        .filter(|&&(p, _)| (p as usize) < end && p as usize + 4 > start)
        .map(|&(p, target)| (p.wrapping_sub(at.offset), target))
        .collect();
    Some(Read { bytes, pointers })
}

pub struct Chunk {
    pub range: Range<usize>,
    pub live: bool,
}

/// A pointer into a chunk keeps the complete allocation. At an allocation
/// boundary, keep both neighbors: an empty payload can point past its header.
/// Numeric constants never act as pointers unless emission marks them.
pub fn mark(chunks: &mut [Chunk], at: u32) {
    let Some(offset) = at.checked_sub(STATIC_BASE) else {
        return;
    };
    let offset = offset as usize;
    if chunks.last().is_none_or(|chunk| offset > chunk.range.end) {
        return;
    }
    let next = chunks.partition_point(|chunk| chunk.range.start <= offset);
    if let Some(last) = next.checked_sub(1) {
        if offset <= chunks[last].range.end {
            chunks[last].live = true;
        }
        if chunks[last].range.start == offset && last > 0 && chunks[last - 1].range.end == offset {
            chunks[last - 1].live = true;
        }
    }
}

pub fn active(section: &mut DataSection, bytes: &[u8], range: Range<usize>) {
    // ruled out: Module allocated the original segment in 32-bit memory.
    let offset = crate::emit::required(u32::try_from(range.start).ok(), "static data offset fits");
    section.active(
        HEAP,
        &ConstExpr::i32_const((STATIC_BASE + offset).cast_signed()),
        bytes[range].iter().copied(),
    );
}

/// O(A + D) work/storage for A allocation records and D segment bytes.
/// Each chunk is visited once; adjacent dead chunks merge without rescanning.
/// Exact encoded pricing guarantees a strict reduction or identical output.
/// The heap-zero segment header is at most 13 bytes (flags, i32.const
/// opcode and signed offset, end, and u32 payload length); leave smaller holes to avoid many tiny segments.
pub fn section(bytes: &[u8], chunks: &[Chunk], visit: &mut impl FnMut()) -> DataSection {
    write(bytes, &segments(bytes, chunks, visit), false)
}

/// The ranges of `bytes` that [`section`] initializes, in address order.
pub(crate) fn segments(
    bytes: &[u8],
    chunks: &[Chunk],
    visit: &mut impl FnMut(),
) -> Vec<Range<usize>> {
    let whole = std::iter::once(0..bytes.len()).collect::<Vec<_>>();
    let mut cuts: Vec<Range<usize>> = Vec::new();
    for chunk in chunks {
        visit();
        if chunk.live {
            continue;
        }
        if let Some(last) = cuts.last_mut()
            && last.end == chunk.range.start
        {
            last.end = chunk.range.end;
        } else {
            cuts.push(chunk.range.clone());
        }
    }
    // No profitable range means no candidate encoding or byte comparison.
    cuts.retain(|cut| cut.len() > 13);
    if cuts.is_empty() {
        return whole;
    }
    let mut kept = Vec::with_capacity(cuts.len() + 1);
    let mut start = 0;
    for cut in cuts {
        kept.push(start..cut.start);
        start = cut.end;
    }
    kept.push(start..bytes.len());
    let size = |ranges: &[Range<usize>]| {
        let mut out = Vec::new();
        write(bytes, ranges, false).encode(&mut out);
        out.len()
    };
    if size(&kept) < size(&whole) {
        kept
    } else {
        whole
    }
}

/// The segments of `ranges`: active at their addresses, or passive, for a
/// shared heap that only its first instance fills (`module.rt.thread.heap`).
pub(crate) fn write(bytes: &[u8], ranges: &[Range<usize>], passive: bool) -> DataSection {
    let mut section = DataSection::new();
    for range in ranges.iter().filter(|r| !r.is_empty()) {
        if passive {
            section.passive(bytes[range.clone()].iter().copied());
        } else {
            active(&mut section, bytes, range.clone());
        }
    }
    section
}

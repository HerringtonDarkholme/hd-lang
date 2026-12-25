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
use hd_base::{Hash128, SliceSort as _};
use std::ops::Range;
use wasm_encoder::{ConstExpr, DataSection, Encode};

/// Where a data symbol's code comes from, which orders the layout
/// ([`lay_out`]): data the toolchain's code names (std and the runtime)
/// first, then dependencies', then the root package's, which edits
/// change most, so an edit there moves no other package's data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum DataRank {
    #[default]
    Toolchain,
    Dependency,
    Root,
}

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
    /// The lowest rank of code that asked for it, and the number of the
    /// first request at that rank ([`Datum::request`]).
    rank: DataRank,
    seq: u32,
}

impl Datum {
    /// Immutable `bytes` whose words at `pointers` are those addresses.
    pub(crate) fn bytes(bytes: Vec<u8>, align: u32, pointers: Vec<(u32, DataAddr)>) -> Self {
        Self {
            bytes,
            pointers,
            slot: None,
            align: align.max(1),
            rank: DataRank::Root,
            seq: u32::MAX,
        }
    }
    /// `size` bytes of zeros, at least one, which the program writes.
    pub(crate) fn slot(size: u32, align: u32) -> Self {
        Self {
            bytes: Vec::new(),
            pointers: Vec::new(),
            slot: Some(size.max(1)),
            align: align.max(1),
            rank: DataRank::Root,
            seq: u32::MAX,
        }
    }
    /// A slot's size and alignment.
    pub(crate) fn as_slot(&self) -> Option<(u32, u32)> {
        self.slot.map(|size| (size, self.align))
    }
    /// Request number `seq` of the module's, from code of rank `rank`.
    /// The symbol keeps its first request at its lowest rank, so the
    /// order of one rank's data depends on that rank's requests alone.
    pub(crate) fn request(&mut self, rank: DataRank, seq: u32) {
        if (rank, seq) < (self.rank, self.seq) {
            (self.rank, self.seq) = (rank, seq);
        }
    }
}

/// What the optimizer can read of data symbol `d` ([`read`]): its bytes
/// and its address words, each target by `ident`, or, for a slot, its
/// size. The link's finish memo names data by this
/// (`crate::module::memo`), as a symbol's content, not its number.
pub(crate) fn content(d: &Datum, ident: impl Fn(DataAddr) -> (Hash128, u32)) -> Hash128 {
    let mut h = hd_base::StableHasher::new("datum");
    h.u32(d.align);
    h.u32(d.slot.unwrap_or(u32::MAX));
    if d.slot.is_none() {
        h.bytes(&d.bytes);
        for &(offset, target) in &d.pointers {
            let (to, at) = ident(target);
            h.u32(offset);
            h.hash(to);
            h.u32(at);
        }
    }
    h.finish()
}

/// Where [`lay_out`] put the data: its bytes from [`STATIC_BASE`], each
/// symbol's address, the immutable allocations, the offsets of the
/// address words, which a session extension relocates, and the address
/// of the gap it left.
pub(crate) struct Layout {
    pub bytes: Vec<u8>,
    /// Each symbol's address, [`UNPLACED`] for one [`lay_out`] left out.
    at: Vec<u32>,
    pub chunks: Vec<Chunk>,
    pub pointers: Vec<u32>,
    pub gap: u32,
}

/// The address of a symbol [`lay_out`] did not place: no code or data the
/// module keeps names it.
const UNPLACED: u32 = u32::MAX;

impl Layout {
    /// The address `at` names.
    pub(crate) fn resolve(&self, at: DataAddr) -> u32 {
        let base = if at.data == DataId::ABS {
            0
        } else {
            // ruled out: the link places every binding literal code still
            // pushes (`Module::place_literals`), and merges every unit's
            // symbols into the module's, before encoding; a symbol left
            // out is one no kept code or data names ([`reached`]).
            *crate::emit::required(
                self.at
                    .get(at.data.0 as usize)
                    .filter(|&&base| base != UNPLACED),
                "a placed data symbol",
            )
        };
        base.wrapping_add(at.offset)
    }

    /// The address `at` names, or `None` when its symbol was left out.
    pub(crate) fn placed(&self, at: DataAddr) -> Option<u32> {
        if at.data == DataId::ABS {
            return Some(at.offset);
        }
        let base = *self.at.get(at.data.0 as usize)?;
        (base != UNPLACED).then(|| base.wrapping_add(at.offset))
    }
}

/// Which symbols of `data` the addresses `roots` reach, directly or
/// through the address words of the symbols they reach: the mark phase of
/// a linker's `--gc-sections` (wasm-ld's `MarkLive`, lld's
/// `markLive`) over data symbols. A session extension lays out only
/// these ([`lay_out`]): the toolchain data its link asked for on behalf
/// of functions it then imports from an earlier module is that module's,
/// so each input's data is that input's own. Cost: one visit per
/// reached symbol and per address word in it.
pub(crate) fn reached(data: &[Datum], roots: impl IntoIterator<Item = DataAddr>) -> Vec<bool> {
    let mut live = vec![false; data.len()];
    let mut stack: Vec<usize> = Vec::new();
    let visit = |at: DataAddr, live: &mut Vec<bool>, stack: &mut Vec<usize>| {
        let k = at.data.0 as usize;
        if at.data != DataId::ABS && k < live.len() && !live[k] {
            live[k] = true;
            stack.push(k);
        }
    };
    for at in roots {
        visit(at, &mut live, &mut stack);
    }
    while let Some(k) = stack.pop() {
        for &(_, target) in &data[k].pointers {
            visit(target, &mut live, &mut stack);
        }
    }
    live
}

/// Places `data` from [`STATIC_BASE`] and writes each address word, as
/// wasm-ld lays out its input segments and applies their relocations.
/// The order is by rank ([`DataRank`]), then alignment, largest first,
/// so padding falls only where the alignment drops, then first request:
/// an edit's data moves only data of its rank and alignment requested
/// after it. `gap` zero bytes, 4-aligned, go before the root package's
/// data: the module's vtables, which every rank's code names. With
/// `keep`, only the symbols it marks are placed ([`reached`]).
/// Cost: sorting the symbols, then linear in the data.
pub(crate) fn lay_out(data: &[Datum], gap: u32, keep: Option<&[bool]>) -> Layout {
    let mut out = Layout {
        bytes: Vec::new(),
        at: vec![UNPLACED; data.len()],
        chunks: Vec::new(),
        pointers: Vec::new(),
        gap: STATIC_BASE,
    };
    let mut order: Vec<usize> = (0..data.len())
        .filter(|&k| keep.is_none_or(|keep| keep[k]))
        .collect();
    order.sort_stable_by_key(|&k| (data[k].rank, std::cmp::Reverse(data[k].align), data[k].seq));
    let root = order.partition_point(|&k| data[k].rank < DataRank::Root);
    for (n, &k) in order.iter().enumerate() {
        if n == root && gap > 0 {
            out.gap = place(&mut out.bytes, 4, gap, None);
        }
        let d = &data[k];
        let bytes = d.slot.is_none().then_some(&d.bytes);
        let at = place(&mut out.bytes, d.align, d.slot.unwrap_or(0), bytes);
        out.at[k] = at;
        if bytes.is_some_and(|b| !b.is_empty()) {
            out.chunks.push(Chunk {
                range: (at - STATIC_BASE) as usize..out.bytes.len(),
                live: false,
            });
        }
    }
    if root == order.len() && gap > 0 {
        out.gap = place(&mut out.bytes, 4, gap, None);
    }
    for (d, &at) in data.iter().zip(&out.at) {
        if at == UNPLACED {
            continue;
        }
        for &(offset, target) in &d.pointers {
            let word = (at - STATIC_BASE + offset) as usize;
            let value = out.resolve(target);
            out.bytes[word..word + 4].copy_from_slice(&value.to_le_bytes());
            out.pointers.push(at - STATIC_BASE + offset);
        }
    }
    out.pointers.sort_stable();
    out
}

/// The address of `bytes`, or of `zeros` zero bytes, placed at the end
/// of `out` at alignment `align`.
fn place(out: &mut Vec<u8>, align: u32, zeros: u32, bytes: Option<&Vec<u8>>) -> u32 {
    let start = out.len().next_multiple_of(align as usize);
    // ruled out: static data is module bytes, and V8 and wasmtime refuse
    // a module over 1 GiB, so it stays below `PENDING`.
    let at = crate::emit::required(
        u32::try_from(start)
            .ok()
            .filter(|&len| len < PENDING - STATIC_BASE),
        "static data",
    );
    out.resize(start, 0);
    match bytes {
        Some(bytes) => out.extend_from_slice(bytes),
        None => out.resize(start + zeros as usize, 0),
    }
    STATIC_BASE + at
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

/// Marks what each live chunk's address words point to, as `mark` marks
/// a root, until no chunk changes: a record that a function reaches
/// keeps the data it points to, a boxed constant's list values. `pointers`
/// are the address words' offsets in `bytes`. Cost: one pass over the
/// address words per level of records that point to records.
pub fn mark_pointed(chunks: &mut [Chunk], bytes: &[u8], pointers: &[u32]) {
    let live_at = |chunks: &[Chunk], offset: usize| {
        let next = chunks.partition_point(|chunk| chunk.range.start <= offset);
        next.checked_sub(1)
            .is_some_and(|k| offset < chunks[k].range.end && chunks[k].live)
    };
    let mut done = vec![false; pointers.len()];
    loop {
        let mut grew = false;
        for (k, &p) in pointers.iter().enumerate() {
            let p = p as usize;
            if done[k] || !live_at(chunks, p) {
                continue;
            }
            done[k] = true;
            grew = true;
            let mut word = [0; 4];
            word.copy_from_slice(&bytes[p..p + 4]);
            mark(chunks, u32::from_le_bytes(word));
        }
        if !grew {
            break;
        }
    }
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

pub fn active(
    section: &mut DataSection,
    bytes: &[u8],
    range: Range<usize>,
    target: hd_base::WasmTarget,
) {
    // ruled out: Module allocated the original segment below 4 GiB.
    let offset = crate::emit::required(u32::try_from(range.start).ok(), "static data offset fits");
    section.active(
        HEAP,
        &heap_offset(target, STATIC_BASE + offset),
        bytes[range].iter().copied(),
    );
}

/// The constant address `at` in the heap, of its index type: a memory64
/// heap's is an `i64`.
#[must_use]
pub fn heap_offset(target: hd_base::WasmTarget, at: u32) -> ConstExpr {
    match target {
        hd_base::WasmTarget::Wasm32 => ConstExpr::i32_const(at.cast_signed()),
        hd_base::WasmTarget::Wasm64 => ConstExpr::i64_const(i64::from(at)),
    }
}

/// O(A + D) work/storage for A allocation records and D segment bytes.
/// Each chunk is visited once; adjacent dead chunks merge without rescanning.
/// Exact encoded pricing guarantees a strict reduction or identical output.
/// The heap-zero segment header is at most 13 bytes (flags, i32.const
/// opcode and signed offset, end, and u32 payload length); leave smaller holes to avoid many tiny segments.
pub fn section(
    bytes: &[u8],
    chunks: &[Chunk],
    visit: &mut impl FnMut(),
    target: hd_base::WasmTarget,
) -> DataSection {
    write(bytes, &segments(bytes, chunks, visit), false, target)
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
        write(bytes, ranges, false, hd_base::WasmTarget::Wasm32).encode(&mut out);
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
pub(crate) fn write(
    bytes: &[u8],
    ranges: &[Range<usize>],
    passive: bool,
    target: hd_base::WasmTarget,
) -> DataSection {
    let mut section = DataSection::new();
    for range in ranges.iter().filter(|r| !r.is_empty()) {
        if passive {
            section.passive(bytes[range.clone()].iter().copied());
        } else {
            active(&mut section, bytes, range.clone(), target);
        }
    }
    section
}

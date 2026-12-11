//! Lists (`crates/hd_wasm/DESIGN.md` §23.7, §23.17, job 9). A list value
//! is the address of its buffer, a counted object holding the capacity,
//! the length, a reserved word that stays 0 (§23.20), and the elements
//! inline. Every copy (`rt:retain_known`) counts one more holder of the
//! same buffer. The ownership passes' `IsUnique` makes the buffer the list's
//! own before a change (`rt:list_unique`): a shared one is copied, and the
//! copied elements' collections are copied in turn, so a nested write
//! never reaches another list. A check or a change that replaces the
//! buffer stores the new one into the place it names
//! (`docs/compiler/tir-v2.md`, "List and Map buffers"). A loop's
//! stable lists come as TIR values: the header a hoisted `IsUnique`
//! leaves, and the length a local holds (`hd_opt::prove`).

use crate::op::Op as I;
use hd_base::StageResult;
use hd_mono::layout::StdKind;
use hd_tir::ir::{Body, Coercion, NONE, Ref, Step, Tag, Topology};
use hd_types::Ty;
use wasm_encoder::BlockType;

use super::Em;

/// How a `ListFill`'s element is laid out byte by byte: one `memory.fill`
/// stores all of a one-byte element's copies (`One`, the value the byte)
/// or of a constant whose bytes are all one byte (`Same`); any other is a
/// store loop (`Mixed`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bytes {
    One,
    Same(u8),
    Mixed,
}
use super::value::{Dst, Src};
use crate::layout::{mem as mem_of, strip_newtype};
use crate::module::{HEADER, HEAP, Val, mem};
use crate::rt::{Elem, Helper, LIST_ELEMS, LIST_LEN, empty_buffer};

/// cost: each transparent wrapper is visited once per body and cached,
/// including misses; each query adds at most one cached lookup. `parent`
/// follows value operands, which precede users (TIR invariant 1), so this
/// walk terminates without recursion or a depth cap.
pub fn constant_origin(
    origins: &mut hd_base::HashMap<u32, Option<u32>>,
    mut r: u32,
    mut parent: impl FnMut(u32) -> Option<u32>,
) -> Option<u32> {
    let mut path = Vec::new();
    let constant = loop {
        let Some(i) = Ref(r).as_inst() else {
            break (r != NONE).then_some(r);
        };
        if let Some(&found) = origins.get(&r) {
            break found;
        }
        path.push(r);
        let Some(next) = parent(i.0) else { break None };
        r = next;
    };
    for r in path {
        origins.insert(r, constant);
    }
    constant
}

// Wasmtime crossover (#2923): repeated-word copies still lose at 1 KiB.
// Keep direct stores below 2 KiB, using the widest scalar's fewest-store
// case for one conservative cutoff across all scalar kinds.
const MIN_TEMPLATE_BYTES: u32 = 2048;

/// cost: one exit record per candidate; no loop or exit is walked or cloned.
/// LLVM's guarded preheader keeps invariant loads off a zero-iteration path.
/// Only an empty, valueless exit permits skipping the original first test.
#[must_use]
pub fn empty_loop_exit(
    b: &Body,
    topo: &Topology,
    l: u32,
    e: hd_tir::own::EntryTest,
) -> Option<u32> {
    crate::work::control(1);
    let exit = *b
        .record(b.data[e.test as usize][1])
        .get(usize::from(!e.leaves_on_true))?;
    if b.ty[l as usize] != Ty::VOID
        || exit == NONE
        || b.tags[exit as usize] != Tag::Block
        || topo.label_of[exit as usize] != NONE
    {
        return None;
    }
    let [list, tail] = b.data[exit as usize];
    let &[jump] = b.record(list) else { return None };
    let [label, value] = b.data[jump as usize];
    (tail == NONE
        && b.tags[jump as usize] == Tag::Break
        && value == NONE
        && b.label_inst.get(label as usize) == Some(&l))
    .then_some(exit)
}

impl Em<'_, '_, '_> {
    pub(super) fn scalar_constant(&mut self, r: u32) -> Option<u32> {
        if Ref(r).as_inst().is_none() {
            return (r != NONE).then_some(r);
        }
        let mut origins = std::mem::take(&mut self.scalar_constants);
        let constant = constant_origin(&mut origins, r, |i| {
            let [a, record] = self.b.data[i as usize];
            match self.b.tags[i as usize] {
                Tag::Coerce
                    if self.b.record(record).first() == Some(&(Coercion::Identity as u32)) =>
                {
                    Some(a)
                }
                Tag::NewStruct if self.newtype(self.ty(i)) => {
                    let [base] = self.b.record(record) else {
                        return None;
                    };
                    Some(*base)
                }
                Tag::Read => {
                    let (base, step) = self.b.read_step(i as usize)?;
                    // A newtype's value-root field is an immutable identity,
                    // unlike a local or any dereferenced place (ir::Place::writable).
                    (matches!(step, Step::Field(0)) && self.newtype(self.ty_of(base)))
                        .then_some(base)
                }
                _ => None,
            }
        });
        self.scalar_constants = origins;
        constant
    }

    /// Scalar constants encoded as a count-zero buffer. A top-level
    /// initializer uses the buffer itself; a local literal copies only
    /// its element bytes into fresh owned storage.
    fn static_scalar_list(&mut self, elem: &Elem, items: &[u32]) -> Option<Vec<u8>> {
        if elem.counted != crate::rt::Counted::None {
            return None;
        }
        let [leaf] = elem.leaves.as_slice() else {
            return None;
        };
        // A body constant has u64 bits; SIMD constants are Vector instructions.
        if leaf.offset != 0 || u32::from(leaf.bytes) != elem.size || leaf.val == Val::V128 {
            return None;
        }
        let len = u32::try_from(items.len()).ok()?;
        let elem_bytes = len.checked_mul(elem.size)?;
        let total = HEADER.checked_add(LIST_ELEMS)?.checked_add(elem_bytes)?;
        let mut bytes = vec![0; usize::try_from(total).ok()?];
        let payload = usize::try_from(HEADER).ok()?;
        bytes[payload..payload + 4].copy_from_slice(&len.to_le_bytes());
        bytes[payload + 4..payload + 8].copy_from_slice(&len.to_le_bytes());

        for (k, r) in items.iter().copied().enumerate() {
            let r = self.scalar_constant(r)?;
            let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
            if self.vals(ty).ok()?.as_slice() != [leaf.val] {
                return None;
            }
            let raw = match leaf.val {
                // A float literal holds f64 bits even when it settles to
                // f32, just as `konst_ops` documents and emits.
                Val::F32 => {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "this is the specified f64-to-f32 literal conversion"
                    )]
                    let value = f64::from_bits(bits) as f32;
                    u64::from(value.to_bits())
                }
                _ => bits,
            }
            .to_le_bytes();
            let width = usize::try_from(elem.size).ok()?;
            let at = usize::try_from(HEADER + LIST_ELEMS).ok()? + k * width;
            bytes[at..at + width].copy_from_slice(&raw[..width]);
        }
        Some(bytes)
    }

    /// The hoisted `IsUnique`s waiting for loop `l` (`hoisted`), run once
    /// before it under its entry test, so an empty loop copies nothing
    /// (`docs/compiler/tir-v2.md`, "Hoisting"): the statements before the
    /// test, which the pass found pure, run once more, then the test. With
    /// no loop (`None`), no test, or in a suspending body, they run
    /// unguarded, which costs only a copy an empty loop did not need.
    /// An empty exit lets the guard cover the loop's preheader as well;
    /// `true` leaves that guard open for the loop emitter to close.
    pub(super) fn hoisted_uniques(&mut self, l: Option<u32>) -> StageResult<bool> {
        let uniques = std::mem::take(&mut self.hoisted);
        if uniques.is_empty() {
            return Ok(false);
        }
        let test = l
            .filter(|_| {
                uniques.iter().any(|&i| {
                    !matches!(
                        self.b.data[i as usize][1],
                        hd_tir::ir::unique_word::DEFERRED_INIT
                            | hd_tir::ir::unique_word::DEFERRED_CACHE
                    )
                })
            })
            .filter(|_| self.susp.is_none())
            .and_then(|l| hd_tir::own::entry_test(self.b, &self.topo, l).map(|e| (l, e)));
        let guarded = test.is_some_and(|(l, e)| {
            empty_loop_exit(self.b, &self.topo, l, e).is_some_and(|exit| self.range(exit).is_none())
        });
        // A carried check later in the block reads whether one of these
        // ran: the flag takes the guard's condition (`local.tee`), or 1
        // when no guard stands over the checks. A value, not a store on
        // each arm, so the code generator keeps the guard's fall-through
        // layout and needs no join for the flag.
        let mut flags = Vec::new();
        for &i in &uniques {
            if self.b.data[i as usize][1] == hd_tir::ir::unique_word::HOISTED
                && let Some(flag) = self.carried_flag(self.b.data[i as usize][0])
            {
                flags.push(flag);
            }
        }
        if let Some((l, e)) = test {
            let prefix: Vec<u32> = hd_tir::own::loop_statements(self.b, l)
                .take(e.prefix)
                .collect();
            // The test may read a hoisted place through its check's result
            // (`while i >= 0 && c > xs[i]:`), which the check defines only
            // under the guard, while the loop's first test runs either way.
            // So that result starts as the place's current header: a pure
            // read sees the same elements before the check as after it,
            // and when the guard fails the loop's first test fails the same
            // way and reads nothing else (#2895).
            // The instructions the replay runs: each prefix statement's
            // subtree and the condition's (TIR numbers a subtree before its
            // root, and the test's arms before the test).
            let cond = Ref(self.b.data[e.test as usize][0]).as_inst().map(|c| c.0);
            let mut read = hd_base::HashSet::default();
            for root in prefix.iter().copied().chain(cond) {
                for x in self.topo.first[root as usize]..=root {
                    hd_tir::ir::slots(self.b, x as usize, |_, w, k| {
                        if matches!(k, hd_tir::ir::Word::Value(_)) {
                            read.insert(w);
                        }
                    });
                }
            }
            for &i in &uniques {
                if read.contains(&i) && self.b.ty[i as usize] != Ty::VOID {
                    // The result holds the place's header with no count of
                    // its own, as the check's result does below.
                    let (h, _, _) = self.place_header(self.b.data[i as usize][0])?;
                    self.f.get(h);
                    self.store(i)?;
                }
            }
            for x in prefix {
                self.inst(x)?;
            }
            self.push(self.b.data[e.test as usize][0])?;
            if e.leaves_on_true {
                self.f.op(I::I32Eqz);
            }
            for &flag in &flags {
                self.f.op(I::LocalTee(flag));
            }
            self.open_if();
        } else {
            for &flag in &flags {
                self.f.i32(1);
                self.f.set(flag);
            }
        }
        let was = self.f.reason;
        for i in uniques {
            if matches!(
                self.b.data[i as usize][1],
                hd_tir::ir::unique_word::DEFERRED_INIT | hd_tir::ir::unique_word::DEFERRED_CACHE
            ) {
                let flag = self.f.local(Val::I32);
                let cache = self.b.data[i as usize][1] == hd_tir::ir::unique_word::DEFERRED_CACHE;
                self.f.i32(0);
                self.f.set(flag);
                self.deferred_uniques
                    .insert(self.b.data[i as usize][0], (flag, cache));
                continue;
            }
            self.f.reason = hd_tir::own::reason(self.b, i as usize);
            let h = self.unique_at(i)?;
            // The header after the check, which the loop's element
            // accesses root at (`hd_opt::prove`); the place keeps its count.
            if self.b.ty[i as usize] != Ty::VOID {
                self.f.get(h);
                self.store(i)?;
            }
        }
        self.f.reason = was;
        if test.is_some() && !guarded {
            self.close();
        }
        Ok(guarded)
    }

    /// The flag of place word `word` that carried checks read
    /// (`unique_word::CARRIED`), a local made on first use; `None` when no
    /// carried check names the word. The words are gathered on the first
    /// question, one pass over the body's instructions.
    pub(super) fn carried_flag(&mut self, word: u32) -> Option<u32> {
        let b = self.b;
        let words = self.carried.get_or_insert_with(|| {
            (0..b.len())
                .filter(|&x| {
                    b.tags[x] == hd_tir::ir::Tag::IsUnique
                        && b.data[x][1] == hd_tir::ir::unique_word::CARRIED
                })
                .map(|x| (b.data[x][0], None))
                .collect()
        });
        let slot = words.get_mut(&word)?;
        Some(*slot.get_or_insert_with(|| self.f.local(Val::I32)))
    }

    /// The element type of list type `t`.
    pub(super) fn elem_ty(&self, t: Ty) -> Ty {
        // ruled out: the driver roots std runtime items before collecting list operations.
        // ruled out: list intrinsic signatures and checked projections supply List[T].
        let (def, args) = self
            .pool()
            .adt_parts(strip_newtype(self.pool(), self.env(), t));
        debug_assert_eq!(self.env().std_kind(def), StdKind::List);
        let items = self.pool().list_items(args);
        // ruled out: the seeded List[T] has one completed generic argument.
        debug_assert_eq!(items.len(), 1);
        items[0]
    }

    /// The element type of list type `t` and its layout for the glue.
    pub(super) fn elem(&mut self, t: Ty) -> StageResult<(Ty, Elem)> {
        let et = self.elem_ty(t);
        let m = mem_of(self.pool(), self.env(), et)?;
        let counted = crate::rt::counted_of(self.input, self.m, et)?;
        let elem = Elem {
            size: m.size,
            leaves: m.leaves,
            counted,
            parts: Vec::new(),
            cyclic: self.cyclic_object(t),
            leaf: crate::rt::leaf_object(self.input, et)?,
        };
        Ok((et, elem))
    }

    /// A local holding the buffer of list or map value `r`.
    pub(super) fn buffer(&mut self, r: u32) -> StageResult<u32> {
        let b = self.f.local(Val::I32);
        self.comp(r, 0)?;
        self.f.set(b);
        Ok(b)
    }

    /// A local holding index `r`, checked against the length of the
    /// buffer in local `b`, or the length in local `len` where a proof
    /// keeps it there: an index past it is `index-out-of-bounds`, a
    /// 64-bit one before it is narrowed (`expr.index.list.range`).
    pub(super) fn index(&mut self, b: u32, r: u32, len: Option<u32>) -> StageResult<u32> {
        let ix = self.f.local(Val::I32);
        let wide = self.vals(self.ty_of(r))? == [Val::I64];
        let w = self.f.local(if wide { Val::I64 } else { Val::I32 });
        self.comp(r, 0)?;
        self.f.set(w);
        self.f.get(w);
        if let Some(len) = len {
            self.f.get(len);
        } else {
            self.f.get(b);
            self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        }
        if wide {
            self.f.op(I::I64ExtendI32U);
            self.f.op(I::I64GeU);
        } else {
            self.f.op(I::I32GeU);
        }
        self.f.op(I::If(BlockType::Empty));
        self.f.helper(Helper::Panic(
            "index-out-of-bounds: list index out of bounds".into(),
        ));
        self.f.op(I::End);
        self.f.get(w);
        if wide {
            self.f.op(I::I32WrapI64);
        }
        self.f.set(ix);
        Ok(ix)
    }

    /// A local holding the address of element `ix` (a local) of the buffer
    /// in local `b`, `LIST_ELEMS` before the element.
    pub(super) fn slot_at(&mut self, b: u32, ix: u32, size: u32) -> u32 {
        let at = self.f.local(Val::I32);
        self.f.get(b);
        self.f.get(ix);
        self.f.u32(size);
        self.f.op(I::I32Mul);
        self.f.op(I::I32Add);
        self.f.set(at);
        at
    }

    /// Source `s` of a `t` value for the place that consumes it: an operand
    /// at its only use moves its count there ([`Em::take`]), any other
    /// value is a copy with counts of its own ([`Em::copy_locals`]).
    pub(super) fn retain_src(&mut self, s: &Src, t: Ty) -> StageResult<Src> {
        match s {
            Src::Ref(r) => self.consumed(*r),
            Src::Locals(ls) => Ok(Src::Locals(self.copy_locals(ls, t)?)),
        }
    }

    /// `NewList`: a buffer sized exactly for the items and the spreads
    /// (`expr.list.spread.insert`), each item stored and each spread's
    /// elements copied in order. An empty literal shares the static empty
    /// buffer, and a top-level binding's literal of constants is static
    /// data when code reads the binding (`Module::binding_literal`).
    pub(super) fn new_list(&mut self, i: u32, spreads: u32, items: u32) -> StageResult<()> {
        let (et, e) = self.elem(self.ty(i))?;
        let items = self.rec(items);
        let spreads = if spreads == hd_tir::ir::NONE {
            Vec::new()
        } else {
            self.rec(spreads)
        };
        let is_spread = |k: usize| spreads.iter().any(|s| *s as usize == k);
        let top = self.b.top_level_initializer(i as usize);
        let literal_len = u32::try_from(items.len()).ok();
        let literal_bytes = literal_len.and_then(|len| len.checked_mul(e.size));
        // cost: one existing scalar encoding for eligible literals, O(n)
        // elements/bytes; short locals keep their direct stores below the
        // measured Wasmtime crossover.
        let literal = if spreads.is_empty()
            && !items.is_empty()
            && (top || literal_bytes.is_some_and(|n| n >= MIN_TEMPLATE_BYTES))
        {
            self.static_scalar_list(&e, &items)
        } else {
            None
        };
        if items.is_empty() {
            let at = empty_buffer(self.m);
            self.f.static_addr(at);
        } else if let (Some(bytes), Some(len), Some(size)) = (literal, literal_len, literal_bytes) {
            if top {
                let at = self.m.binding_literal(&bytes, HEADER);
                self.f.binding_static(at);
            } else {
                let b = self.f.local(Val::I32);
                self.f.u32(len);
                self.f.helper(Helper::ListBuf { elem: e.clone() });
                self.f.set(b);
                self.f.get(b);
                self.f.u32(len);
                self.f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
                self.f.get(b);
                self.f.u32(LIST_ELEMS);
                self.f.op(I::I32Add);
                let payload = &bytes[(HEADER + LIST_ELEMS) as usize..];
                if let Some(&byte) = payload.first()
                    && payload.iter().all(|&other| other == byte)
                {
                    self.f.u32(u32::from(byte));
                    self.f.u32(size);
                    self.f.push(crate::bulk::fill(HEAP));
                } else {
                    let at = self.m.static_bytes(payload, e.size);
                    self.f.static_addr(at);
                    self.f.u32(size);
                    self.f.push(crate::bulk::copy(HEAP, HEAP));
                }
                self.f.get(b);
            }
        } else {
            let n = self.f.local(Val::I32);
            self.f
                .u32(u32::try_from(items.len() - spreads.len()).expect("items"));
            self.f.set(n);
            let mut sources = Vec::new();
            for (k, r) in items.iter().enumerate() {
                if !is_spread(k) {
                    continue;
                }
                let sb = self.buffer(*r)?;
                self.f.get(n);
                self.f.get(sb);
                self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
                self.f.op(I::I32Add);
                self.f.set(n);
                sources.push(sb);
            }
            let b = self.f.local(Val::I32);
            self.f.get(n);
            self.f.helper(Helper::ListBuf { elem: e.clone() });
            self.f.set(b);
            self.f.get(b);
            self.f.get(n);
            self.f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
            // `at` walks the elements, `LIST_ELEMS` before each.
            let at = self.f.local(Val::I32);
            self.f.get(b);
            self.f.set(at);
            let mut next = sources.into_iter();
            for (k, r) in items.iter().enumerate() {
                if is_spread(k) {
                    let sb = next.next().expect("one buffer per spread");
                    let bytes = self.f.local(Val::I32);
                    self.f.get(sb);
                    self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
                    self.f.u32(e.size);
                    self.f.op(I::I32Mul);
                    self.f.set(bytes);
                    self.f.get(at);
                    self.f.u32(LIST_ELEMS);
                    self.f.op(I::I32Add);
                    self.f.get(sb);
                    self.f.u32(LIST_ELEMS);
                    self.f.op(I::I32Add);
                    self.f.get(bytes);
                    self.f.push(crate::bulk::copy(HEAP, HEAP));
                    if e.counts() {
                        self.f.get(at);
                        self.f.u32(LIST_ELEMS);
                        self.f.op(I::I32Add);
                        self.f.get(sb);
                        self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
                        self.f.helper(Helper::CopyElems { elem: e.clone() });
                    }
                    self.f.get(at);
                    self.f.get(bytes);
                    self.f.op(I::I32Add);
                    self.f.set(at);
                } else {
                    let s = self.retain_src(&Src::Ref(*r), et)?;
                    self.write_new(Dst::Mem(at, LIST_ELEMS, &e.leaves), &s)?;
                    self.f.get(at);
                    self.f.u32(e.size);
                    self.f.op(I::I32Add);
                    self.f.set(at);
                }
            }
            self.f.get(b);
        }
        self.store(i)
    }

    /// `ListLen`.
    pub(super) fn list_len(&mut self, i: u32, list: u32) -> StageResult<()> {
        self.elem(self.ty_of(list))?;
        let b = self.buffer(list)?;
        self.f.get(b);
        self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        self.store(i)
    }

    /// The element type of list type `t` and a local holding the address
    /// of its slot `ix` in the buffer in local `b`, the index checked
    /// against the length; for a map type, of the value of entry `ix`, a
    /// `MapEntry`'s number. Either address is `LIST_ELEMS` before the
    /// value.
    pub(super) fn elem_slot(&mut self, b: u32, t: Ty, ix: u32) -> StageResult<(Ty, u32)> {
        if self.cx().is_map(t) {
            // `LIST_ELEMS` before the value, as a list's slot is.
            let (vt, at) = self.map_value_at(b, t, ix)?;
            let x = self.f.local(Val::I32);
            self.f.get(at);
            self.f.u32(LIST_ELEMS);
            self.f.op(I::I32Sub);
            self.f.set(x);
            return Ok((vt, x));
        }
        let (et, e) = self.elem(t)?;
        let ix = self.index(b, ix, None)?;
        Ok((et, self.slot_at(b, ix, e.size)))
    }

    /// `ListPush`: the value is stored at the length, after the buffer,
    /// which the passes' `IsUnique` made the list's own, has room for it.
    /// A buffer with room left is the fast path. Any
    /// other goes through `rt:list_grow`, which moves a full buffer into
    /// the operand's place, keeping the length. A push a proof gave room
    /// (`room`, [`hd_tir::ir::IntrinsicOp::ROOM`]) tests nothing.
    pub(super) fn list_push(&mut self, args: &[u32], room: bool) -> StageResult<()> {
        let (et, e) = self.elem(self.ty_of(args[0]))?;
        let b = self.buffer(args[0])?;
        let n = self.f.local(Val::I32);
        self.f.get(b);
        self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        self.f.set(n);
        if !room {
            self.f.get(n);
            self.f.get(b);
            self.f.op(I::I32Load(mem(HEAP, 0, 2)));
            self.f.op(I::I32Eq);
            self.f.op(I::If(BlockType::Empty));
            self.f.get(b);
            self.f.cold_helper(
                Helper::ListGrow { elem: e.clone() },
                vec![Val::I32],
                vec![Val::I32],
            );
            self.f.set(b);
            self.put_back(args[0], b)?;
            self.f.op(I::End);
        }
        let at = self.slot_at(b, n, e.size);
        let s = self.retain_src(&Src::Ref(args[1]), et)?;
        self.write_new(Dst::Mem(at, LIST_ELEMS, &e.leaves), &s)?;
        self.f.get(b);
        self.f.get(n);
        self.f.i32(1);
        self.f.op(I::I32Add);
        self.f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
        Ok(())
    }

    /// `ListFill` `i`: `count` copies of the value after the length, which
    /// is stored once, at the end; the operation's precondition is the
    /// room, so nothing tests the capacity. Elements of one byte, and a
    /// constant whose bytes are all one byte, as `0` or `-1` of any width,
    /// are one `memory.fill`. Any other is a store loop over a pointer
    /// that steps by the element size, where the moved value takes the
    /// first slot and each later one is a copy with a count of its own
    /// (the operation's stated `Retain`, `hd_tir::own::list_fill`), as
    /// Rust's `vec![x; n]` clones `n - 1` times; at a count of 0 the
    /// moved value is released.
    pub(super) fn list_fill(&mut self, i: u32, args: &[u32]) -> StageResult<()> {
        use hd_tir::ir::count::Part as CountPart;
        let (et, e) = self.elem(self.ty_of(args[0]))?;
        let b = self.buffer(args[0])?;
        let (n, count) = (self.f.local(Val::I32), self.f.local(Val::I32));
        self.f.get(b);
        self.f.op(I::I32Load(mem(HEAP, u64::from(LIST_LEN), 2)));
        self.f.set(n);
        self.push(args[2])?;
        self.f.set(count);
        let at = self.slot_at(b, n, e.size);
        let bytes = self.fill_bytes(args[1], et, &e)?;
        if bytes == Bytes::Mixed {
            let counted = self.counted(self.ty_of(args[1]));
            let reason = counted
                .then(|| self.required_operation_count(i, Tag::Retain, CountPart::Operand(1)));
            // The value in locals of its own, stored from each round.
            let s = self.consumed(args[1])?;
            let ls: Vec<u32> = (self.vals(et)?.into_iter())
                .map(|v| self.f.local(v))
                .collect();
            self.write_new(Dst::Locals(&ls), &s)?;
            let value = Src::Locals(ls.clone());
            let end = self.f.local(Val::I32);
            self.f.get(count);
            self.f.op(I::If(BlockType::Empty));
            {
                self.f.get(at);
                self.f.get(count);
                self.f.u32(e.size);
                self.f.op(I::I32Mul);
                self.f.op(I::I32Add);
                self.f.set(end);
                self.write_new(Dst::Mem(at, LIST_ELEMS, &e.leaves), &value)?;
                self.f.op(I::Block(BlockType::Empty));
                self.f.op(I::Loop(BlockType::Empty));
                self.f.get(at);
                self.f.u32(e.size);
                self.f.op(I::I32Add);
                self.f.set(at);
                self.f.get(at);
                self.f.get(end);
                self.f.op(I::I32GeU);
                self.f.op(I::BrIf(1));
                if let Some(reason) = reason {
                    self.because(reason, |em| em.count_locals(&ls, et, true))?;
                }
                self.write_new(Dst::Mem(at, LIST_ELEMS, &e.leaves), &value)?;
                self.f.op(I::Br(0));
                self.f.op(I::End);
                self.f.op(I::End);
            }
            if let Some(reason) = reason {
                self.f.op(I::Else);
                self.because(reason, |em| em.count_locals(&ls, et, false))?;
            }
            self.f.op(I::End);
        } else {
            self.f.get(at);
            self.f.i32(LIST_ELEMS.cast_signed());
            self.f.op(I::I32Add);
            if let Bytes::Same(byte) = bytes {
                self.f.i32(i32::from(byte));
            } else {
                let s = self.consumed(args[1])?;
                self.push_src(&s)?;
            }
            // `memory.fill` takes a length in bytes.
            self.f.get(count);
            if e.size != 1 {
                self.f.u32(e.size);
                self.f.op(I::I32Mul);
            }
            self.f.push(crate::bulk::fill(HEAP));
        }
        self.f.get(b);
        self.f.get(n);
        self.f.get(count);
        self.f.op(I::I32Add);
        self.f.op(I::I32Store(mem(HEAP, u64::from(LIST_LEN), 2)));
        Ok(())
    }

    /// The bytes of value `v`, an element `e` of type `t`, a `ListFill`
    /// stores ([`Bytes`]).
    fn fill_bytes(&self, v: u32, t: Ty, e: &Elem) -> StageResult<Bytes> {
        if e.leaves.len() != 1 || self.counted(t) {
            return Ok(Bytes::Mixed);
        }
        if Ref(v).as_inst().is_none() && v != NONE && t != Ty::STRING {
            let bits = self.b.consts[(v & !Ref::CONST_BIT) as usize].1;
            let whole = matches!(self.vals(t)?[..], [Val::I32 | Val::I64 | Val::F64]);
            let bytes = bits.to_le_bytes();
            let width = (e.size as usize).min(bytes.len());
            if whole && width > 0 && bytes[..width].iter().all(|&x| x == bytes[0]) {
                return Ok(Bytes::Same(bytes[0]));
            }
        }
        Ok(if e.size == 1 {
            Bytes::One
        } else {
            Bytes::Mixed
        })
    }

    /// `ListReserve`: room for `count` more elements, through
    /// [`Helper::ListRoom`] with no most, which copies a shared buffer;
    /// the buffer it returns goes back into the operand's place. A count
    /// of 0 moves nothing, so an empty list keeps the static empty buffer.
    pub(super) fn list_reserve(&mut self, args: &[u32]) -> StageResult<()> {
        let (_, e) = self.elem(self.ty_of(args[0]))?;
        let b = self.buffer(args[0])?;
        self.f.get(b);
        self.push(args[1])?;
        self.f.i32(-1);
        self.f.helper(Helper::ListRoom { elem: e });
        self.f.set(b);
        self.put_back(args[0], b)
    }

    /// std's changes of a list through a reference: `list_truncate(items:
    /// &mut List[T], n)`, `list_extend(items, other)`,
    /// and `list_room(items, extra, most)`. The list is read through its
    /// reference, changed by its helper, and its buffer stored back; a
    /// promoted `Ref`'s place (`hd_tir::own::promote::changed_in_place`)
    /// is read and written. The other arguments are lent: the helper keeps
    /// no count of them. `list_room` is [`Helper::ListRoom`] itself, the
    /// routine `list_extend` reserves with.
    pub(super) fn list_ref_change(&mut self, key: &str, args: &[u32]) -> StageResult<()> {
        let source = hd_tir::own::promote::reference_source(self.b, args[0] as usize);
        let promoted = self.promoted(hd_tir::ir::u32_of(source));
        // ruled out: a first argument that is no reference. The intrinsic
        // table (`hd_resolve::intrinsics`) gives each a `&mut` first, and
        // std declares it `items: &mut List[T]`, a promoted one too.
        let (lt, _) = (self.cx().reference(self.b.ty[source])).expect("`&mut List[T]`");
        let (_, elem) = self.elem(lt)?;
        let helper = match key {
            "list_truncate" => Helper::ListTruncate { elem },
            "list_extend" => Helper::ListExtend { elem },
            // `list_room`, the one key left.
            _ => Helper::ListRoom { elem },
        };
        let at = self.f.local(Val::I32);
        self.comp(args[0], 0)?;
        if !promoted {
            self.f.set(at);
            self.f.get(at);
            self.f.get(at);
            self.f.op(I::I32Load(mem(HEAP, 0, 2)));
        }
        for &a in &args[1..] {
            self.push(a)?;
        }
        self.f.helper(helper);
        if promoted {
            self.f.set(at);
            self.put_buffer(self.b.data[source][0], at)?;
        } else {
            self.f.op(I::I32Store(mem(HEAP, 0, 2)));
        }
        Ok(())
    }
}

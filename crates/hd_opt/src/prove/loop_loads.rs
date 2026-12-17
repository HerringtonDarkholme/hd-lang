//! Invariant loads hoisted out of loops, and bounds guards a dominating
//! loop test decides (#2368). Both run in release, after the vector proofs.
//!
//! A load through a reference, `[*$xs .buffer .ptr]`, gives the same value
//! on every iteration of a loop that writes no memory: the loop's stores go
//! only to unaddressed locals, and it calls nothing but pure intrinsics,
//! panics, which leave the loop, and functions whose whole-program write
//! summary says they write nothing their caller reaches
//! ([`super::Cx::call_writes`], #2374). Writes from elsewhere are what alias
//! analysis must rule out in LLVM's LICM (`promoteLoopAccessesToScalars`)
//! and Cranelift's alias-analysis load elimination. The complete loop's
//! writer census includes inlined code and reachable callbacks. Raw writes
//! (`Ptr.write`, a `mem_store_*`, a `Store` into a `ptr` place), any other
//! call (a `dyn` or function value call included), any count or drop that
//! may free, and any suspension point make the loop not read-only.
//!
//! A loop with only typed pointer writes or plain stores through mutable
//! borrowed parameters may still give up loads through a shared formal. The
//! pairwise parameter guarantee (`ref.excl.params.disjoint`) separates
//! the parameter accesses. A typed `Ptr` write cannot change bytes of a
//! live shared referent (`module.rt.ptr.write.shared`). This says nothing
//! about offsets relative to a mutable header, or about global, counted or
//! captured writes: such writers, opaque calls and possible finalizers
//! invalidate the read. This is LLVM `ScopedNoAliasAA`'s scoped model,
//! rather than a whole-call no-write promise for every shared reference.
//!
//! A loop whose only writers write the room of one header object `*$p`
//! (a direct store, a store through `ptr_mut`, or a `ptr_write`, offset
//! from a room pointer read out of `*$p`) keeps the loads of `*$p`
//! itself, `&mut` included: std offsets a room pointer only within its
//! allocation (`module.rt.ptr.offset.in-room`), and a room never holds the
//! header that owns it (`module.rt.buffer.not-copyable`). These are
//! distinct identified objects, as in LLVM `BasicAA`. A pointer offset from
//! any other room, such as a row's room inside `*$p`'s room, may write
//! another header and keeps every load.
//! Bounds loaded before the loop also require no intervening unknown
//! writer. An induction must still be unreachable by a reference.
//!
//! A load's key names its place from a local that keeps its value: the
//! root its definitions reach ([`super::places`]) is not stored, nor
//! emptied by a move or drop of a place overlapping the key, from where
//! the chain read it to the loop's end, nor is memory the chain read
//! through a reference written there. A copy `k = r` of a reference
//! followed by `r = ys` keeps `k`'s loads in the loop.
//!
//! The load is read once before the loop into a new local. That read runs
//! even when the loop runs no iteration, which is safe: each step of its
//! place is a field or a dereference of a live reference, never an
//! element or a payload, so it reads valid memory, right before the loop.
//!
//! A guard `if i >= n: panic(..)` in such a loop whose test is `i < m`,
//! with `i` the exact induction from 0 by 1 ([`Lists::induction`]), is
//! decided when `n` and `m` are the same value or loads of one place that
//! nothing writes between `m`'s load and the loop's end, as LLVM's
//! `ConstraintElimination` and Go's `prove` drop a check that a dominating
//! condition implies. Its condition becomes the constant `false`, which the
//! backend folds as any literal condition. `i <= m` and any other test keep
//! the guard.
//!
//! Cost: one census of the body's instructions marks, by preorder number,
//! the ones that may write memory, the loads through a reference and
//! the guards of a panicking bounds test. A loop is read-only when no writer
//! falls in its body's interval, a binary search per block it runs, and
//! it walks only its marked loads, and its marked guards when its test
//! is an induction's, as `Lists::loop_accesses` does: O(n + Σ marked
//! members per loop), not every instruction of a nest per enclosing loop.
//! Each definition a key follows is computed once ([`super::places`]).
//! Control dependence takes one reverse pass. Call markers share the
//! writer preorder, adding one binary search per loop body block
//! and one constant-time profitability check per candidate.
//! The scoped-writer census adds O(n) storage and at most two destination queries
//! per store; prefix counts answer intervening writes without rescanning.
//! A marked read costs one walk of its place's words. Private record
//! exposure and direct field writes cost O(rows + locals + distinct
//! place words). Hash grouping preserves first-use order in the output.

use super::places::{Def, Defs, Key};
use super::{Induction, Lists, Topology};
use hd_base::{HashMap, HashSet, LocalId, SliceSort as _};
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, PlaceRoot, Proj, ReadMode, Ref, Tag, local_flags, place, u32_of,
};
use hd_types::{Prim, Ty};

/// The intrinsic calls that write no memory and always return.
pub(super) const PURE: &[&str] = &[
    "ptr_offset",
    "ptr_ref",
    "ptr_mut",
    "ptr_size_of",
    "ptr_align_of",
    "ptr_needs_drop",
    "int_count_ones",
    "int_leading_zeros",
    "int_trailing_zeros",
    "int_rotate_left",
    "int_rotate_right",
    "int_max",
    "int_min",
    "int_wrapping_add",
    "int_wrapping_sub",
    "int_wrapping_mul",
    "int_widening_mul",
    "bytes_len",
    "char_scalar",
    "f32_to_bits",
    "f32_from_bits",
    "f64_to_bits",
    "f64_from_bits",
    "mem_load_u8",
    "mem_load_u16",
    "mem_load_u32",
    "mem_load_u64",
];

/// A load group leaving its loop: the loop, the block and position its
/// read goes to, its place's root local and steps, its type and its loads.
type Hoist = (u32, (u32, u32), (u32, Vec<Proj>), Ty, Vec<u32>);

/// Like LLVM SROA, distinguish an address taken *through* a stored
/// reference from an address of its containing record. Only the latter
/// exposes a slot. A single whole initializer and direct field updates
/// suffice to identify the fields that never change. No aggregate copies
/// or field expansion: one row per local and one entry per written field.
struct FieldWrites {
    exposed: Vec<bool>,
    init: Vec<u32>,
    changed: HashSet<(u32, u32)>,
}

impl FieldWrites {
    fn new(b: &Body, sets: &super::Sets) -> Self {
        let mut init = vec![NONE; b.local_ty.len()];
        let mut changed = HashSet::default();
        let exposed = hd_tir::inline::storage_exposure(b, &mut || super::scans(1));
        for (l, row) in init.iter_mut().enumerate() {
            let flags = b.local_flags[l];
            if exposed[l] || sets.loan_roots[l] || flags & local_flags::PARAM != 0 {
                continue;
            }
            let [(first, value), rest @ ..] = &sets.stores[l] else {
                continue;
            };
            if *value == NONE {
                continue;
            }
            let simple = rest.iter().all(|&(store, v)| {
                super::scans(1);
                let mut steps = b.view(b.data[store as usize][0]).steps(b);
                let (Some(Proj::Field(field)), None) = (steps.next(), steps.next()) else {
                    return false;
                };
                changed.insert((u32_of(l), field));
                v == NONE
            });
            if simple && !rest.is_empty() {
                *row = *first;
            }
        }
        Self {
            exposed,
            init,
            changed,
        }
    }
    // Local slot changes are already checked by holds(). A Drop can
    // also free memory or run user code, except on uncounted values.
    // Empty clears the slot of a preceding move. Require adjacency
    // in the same statement list so the query is constant time.
    fn private_write(
        &self,
        b: &Body,
        topo: &Topology,
        cx: &dyn super::Cx,
        i: usize,
        cell: &dyn Fn(usize) -> bool,
    ) -> bool {
        let word = match b.tags[i] {
            Tag::Store => {
                return b
                    .stored_local(i)
                    .is_some_and(|(l, _)| self.init[l.idx()] != NONE && !cell(l.idx()));
            }
            Tag::Drop => b.data[i][0],
            Tag::Intrinsic
                if IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::Empty)
                    && i > 0
                    && b.tags[i - 1] == Tag::Read
                    && b.data[i - 1][1] == ReadMode::Move as u32
                    && topo.blk[i] == topo.blk[i - 1]
                    && topo.pos[i].checked_sub(1) == Some(topo.pos[i - 1]) =>
            {
                b.data[i - 1][0]
            }
            _ => return false,
        };
        let place = b.view(word);
        place.whole()
            && place.local().is_some_and(|l| {
                let k = l as usize;
                !cell(k)
                    && !self.exposed[k]
                    && (b.tags[i] != Tag::Drop || !cx.release_effect(b.local_ty[k]))
            })
    }
}

/// LLVM `TypeBasedAliasAnalysis` uses frontend metadata. Here a direct
/// field of a counted object has its declared hd type throughout its
/// lifetime (ref.box.new, ref.excl.alias.counted-access). Different
/// primitive leaves cannot overlap. Exclude string (owns memory), enum
/// payloads, arbitrary pointers and aggregate stores. A room pointer has
/// one usize address, so a usize store must invalidate it too.
fn scalar_bit(ty: Ty) -> Option<u32> {
    Prim::ALL
        .get(ty.0 as usize)
        .filter(|&&p| p != Prim::String)
        .map(|_| 1 << ty.0)
}

fn counted_store(lists: &Lists<'_>, i: usize) -> Option<u32> {
    let b = lists.b;
    if b.tags[i] != Tag::Store {
        return None;
    }
    let p = b.view(b.data[i][0]);
    let root = p.local()?;
    let mut steps = p.steps(b);
    if !matches!(
        (steps.next(), steps.next(), steps.next()),
        (Some(Proj::Deref), Some(Proj::Field(_)), None)
    ) || !super::counted_pointer(lists.cx, b.local_ty[root as usize])
    {
        return None;
    }
    scalar_bit(b.value_ty(b.data[i][1])?)
}

/// One loop's facts.
struct LoopFacts<'a, 'b> {
    lists: &'a Lists<'b>,
    defs: &'a Defs<'b>,
    fields: &'a FieldWrites,
    /// Instructions that may write memory, before each index.
    kills: &'a [u32],
    /// Writers not scoped to a distinct mutable borrowed parameter.
    unscoped_kills: &'a [u32],
    /// The loop.
    l: u32,
    /// The loop's first instruction.
    first: u32,
    /// Whether nothing in the loop may write memory. Otherwise only frozen
    /// places leave it ([`Self::frozen`]).
    read_only: bool,
    /// All writers preserve direct reads through a fixed shared formal.
    /// Unscoped raw writes still invalidate intervening guard proofs.
    parameter_stable: bool,
    /// Primitive fields written through counted pointers, or all bits
    /// for an unknown writer. Used only for moving direct copy loads.
    written: u32,
    /// The parameter `p` whose header's room the loop's every writer
    /// writes, if one is ([`room_object`]).
    room_writes: Option<u32>,
    /// A call can require the backend to preserve loop-live registers.
    crosses_call: bool,
    conditional: &'a [bool],
    /// Whether a local lives in a cell or slot of the loop's sub-body.
    cell: &'a dyn Fn(usize) -> bool,
}

/// Only typed pointer operations carry `module.rt.ptr.write.shared`.
/// A `Ptr` read moves a value without changing its bytes. A store through
/// `Ptr.as_mut` writes through the same pointer. Stop at the first other
/// dereference: an address loaded from the referent has no such proof.
fn pointer_access(lists: &Lists<'_>, facts: &super::BodyFacts, i: usize) -> bool {
    let b = lists.b;
    match b.tags[i] {
        Tag::Call => matches!(
            lists.intrinsic(u32_of(i)).as_deref(),
            Some("ptr_write" | "ptr_read")
        ),
        Tag::Store => {
            let dest = b.view(b.data[i][0]);
            let hd_tir::ir::Root::Value(value) = dest.root else {
                return false;
            };
            let mut steps = dest.steps(b);
            if steps.next() != Some(Proj::Deref) || !steps.all(|s| matches!(s, Proj::Field(_))) {
                return false;
            }
            let address = facts.counters(b).source(value);
            Ref(address).as_inst().is_some()
                && lists.intrinsic(address).as_deref() == Some("ptr_mut")
        }
        _ => false,
    }
}

/// The parameter whose header's room pointer writer `i` writes through:
/// the pointer is offset (`ptr_offset`) from a room pointer read out of
/// `*$p` (`Cx::room_pointer`), through copies and aliases. Each step goes
/// to an earlier instruction, so the walk ends within the body.
fn room_object(
    origins: &mut HashMap<u32, Option<u32>>,
    lists: &Lists<'_>,
    defs: &Defs<'_>,
    facts: &super::BodyFacts,
    i: usize,
) -> Option<u32> {
    let b = lists.b;
    let v = match b.tags[i] {
        Tag::Store => {
            let dest = b.view(b.data[i][0]);
            match dest.root {
                // A dereference of a pointer stored in the room could
                // write the header itself. Allow only field projections.
                hd_tir::ir::Root::Ptr(value)
                    if dest.steps(b).all(|step| matches!(step, Proj::Field(_))) =>
                {
                    value
                }
                hd_tir::ir::Root::Value(value) => {
                    let address = facts.counters(b).source(value);
                    *b.call_args(Ref(address).as_inst()?.0 as usize).first()?
                }
                _ => return None,
            }
        }
        Tag::Call => *b.call_args(i).first()?,
        _ => return None,
    };
    // cost: memoize successes and misses, visiting each ptr_offset
    // at most once across writers sharing a chain.
    let mut path = Vec::new();
    let result = room_base(lists, defs, i, v, origins, &mut path);
    for row in path {
        origins.insert(row, result);
    }
    result
}

fn room_base(
    lists: &Lists<'_>,
    defs: &Defs<'_>,
    i: usize,
    mut v: u32,
    origins: &HashMap<u32, Option<u32>>,
    path: &mut Vec<u32>,
) -> Option<u32> {
    let b = lists.b;
    let mut before = i;
    loop {
        v = lists.source(v);
        let j = Ref(v).as_inst()?.0 as usize;
        if j >= before {
            return None;
        }
        if let Some(cached) = origins.get(&v) {
            return *cached;
        }
        path.push(v);
        before = j;
        match b.tags[j] {
            Tag::Call if lists.intrinsic(u32_of(j)).as_deref() == Some("ptr_offset") => {
                v = *b.call_args(j).first()?;
            }
            Tag::Read if lists.cx.room_pointer(b, b.data[j][0]) => {
                let key = defs.place(&b.decode_place(b.data[j][0])?, u32_of(j))?.key;
                return (defs.derefs(key) == 1 && defs.proj(key).first() == Some(&Proj::Deref))
                    .then(|| defs.local(key));
            }
            _ => return None,
        }
    }
}

/// Hoists `b`'s invariant loads and decides its guards.
///
/// # Errors
/// The splice of the hoisted loads failing, a malformed body.
pub(super) fn run(b: &mut Body, cx: &dyn super::Cx) -> Result<(), String> {
    if !b.tags.contains(&Tag::Loop) {
        return Ok(());
    }
    let f = super::BodyFacts::new(b);
    let stored = |sub, local| super::stored(b, sub, local);
    let defs = Defs::new(b, &f.topo, &f.nest, &f.sets, &stored, Some(cx));
    let fields = FieldWrites::new(b, &f.sets);
    // `kills[i]`: how many instructions before `i` may write memory.
    let mut kills = vec![0u32; b.len() + 1];
    let mut unscoped_kills = vec![0u32; b.len() + 1];
    let mut decided = Vec::new();
    let mut reads = super::readback::Available::default();
    let mut hoists: Vec<Hoist> = Vec::new();
    {
        let plain = |i: usize| -> bool {
            let sub = f.topo.sub[i];
            let cell = |local: usize| stored(sub, local);
            if fields.private_write(b, &f.topo, cx, i, &cell) {
                return true;
            }
            !f.lists(b, cx, &cell).writes_memory(i)
        };
        // Each pairs an instruction with its preorder number, sorted.
        let (mut writers, mut loads, mut guards) = (Vec::new(), Vec::new(), Vec::new());
        let mut unscoped = Vec::new();
        let mut calls = Vec::new();
        // Blocks follow their contents. Forward the closest genuine
        // conditional through nested scopes in one reverse pass.
        // A canonical loop guard is not a conditional use within
        // a trip. Its other arm leaves the loop. Just as for a guard
        // followed by straight-line code, every completed iteration
        // takes the non-exiting arm. This is a profitability decision
        // only: load_key still proves safety on the zero-trip path.
        // The direct statements and guard arms are disjoint per loop.
        let mut entered = vec![false; b.len()];
        for (row, &tag) in b.tags.iter().enumerate() {
            if tag == Tag::Loop
                && let Some((test, _, [a, bails])) = hd_tir::own::loop_test(b, u32_of(row))
                && a != bails
            {
                let body = b.record(b.data[test as usize][1])[usize::from(a)];
                if body != NONE {
                    entered[body as usize] = true;
                }
            }
        }
        let mut conditional = vec![false; b.len()];
        #[cfg(test)]
        super::scans(b.len());
        for i in (0..b.len()).rev() {
            let block = f.topo.blk[i];
            if block == NONE {
                continue;
            }
            let owner = f.topo.owner[block as usize];
            if owner == NONE {
                continue;
            }
            conditional[i] = match b.tags[owner as usize] {
                Tag::If => !entered[block as usize],
                Tag::Match | Tag::And | Tag::Or => true,
                Tag::Loop => false,
                _ => conditional[owner as usize],
            };
        }
        let mut pointer_places = HashMap::default();
        // Each pointer writer's room header ([`room_object`]).
        let mut origins = HashMap::default();
        let mut rooms: HashMap<u32, u32> = HashMap::default();
        // Cost: classify once per writer, fold into the existing room
        // census. Each load tests one bit regardless of the writer count.
        let mut scalars = HashMap::default();
        for i in 0..b.len() {
            let kill = !plain(i);
            kills[i + 1] = kills[i] + u32::from(kill);
            let cell = |local: usize| stored(f.topo.sub[i], local);
            let lists = f.lists(b, cx, &cell);
            let scoped = kill
                && super::load_reuse::store_key(&lists, &defs, i).is_some_and(|(_, scoped)| scoped);
            unscoped_kills[i + 1] = unscoped_kills[i] + u32::from(kill && !scoped);
            let (x, e) = (u32_of(i), f.nest.entry(u32_of(i)));
            if e == NONE {
                continue;
            }
            let in_loop = f.topo.loop_of[i] != NONE;
            if in_loop
                && match b.tags[i] {
                    Tag::Call => {
                        !lists.calls_panic(x)
                            && lists
                                .intrinsic(x)
                                .is_none_or(|name| !PURE.contains(&name.as_str()))
                    }
                    Tag::CallValue => true,
                    // Apply the same pure-operation test to dedicated
                    // TIR primitives as to named intrinsics. In particular,
                    // a flag query does not imply a call-clobbered region.
                    Tag::Intrinsic => kill,
                    _ => false,
                }
            {
                calls.push((e, x));
            }
            if in_loop && !f.awaits[f.topo.sub[i] as usize] {
                reads.visit(&lists, i, &kills);
            }
            if kill {
                writers.push((e, x));
                let pointer = !scoped
                    && in_loop
                    && match b.tags[i] {
                        Tag::Store => *pointer_places
                            .entry(b.data[i][0])
                            .or_insert_with(|| pointer_access(&lists, &f, i)),
                        Tag::Call => pointer_access(&lists, &f, i),
                        _ => false,
                    };
                if !scoped && !pointer {
                    unscoped.push((e, x));
                    if in_loop && let Some(bit) = counted_store(&lists, i) {
                        scalars.insert(x, bit);
                    }
                }
                // A raw store is still an unscoped writer. Prove only
                // disjointness from the header that owns this allocation.
                let raw = in_loop
                    && b.tags[i] == Tag::Store
                    && matches!(b.view(b.data[i][0]).root, hd_tir::ir::Root::Ptr(_));
                if (pointer || raw)
                    && let Some(p) = room_object(&mut origins, &lists, &defs, &f, i)
                {
                    rooms.insert(x, p);
                }
            } else if in_loop && load_through_ref(&lists, &defs, x) {
                loads.push((e, x));
            } else if in_loop && guard_shape(&lists, x).is_some() {
                guards.push((e, x));
            }
        }
        writers.sort_stable();
        unscoped.sort_stable();
        calls.sort_stable();
        loads.sort_stable();
        guards.sort_stable();
        let mut claimed = vec![false; b.len()];
        // cost: one guard and two definitions per distinct inner loop.
        // No recursive search through nested counters. Each candidate
        // reuses the body's source and dominance indexes.
        let mut descending = HashMap::default();
        // Outer loops first (a loop follows its body), so a load leaves
        // the outermost read-only loop it is invariant in.
        for l in (0..b.len()).rev().filter(|&l| b.tags[l] == Tag::Loop) {
            let sub = f.topo.sub[l];
            if f.awaits[sub as usize] {
                continue;
            }
            let cell = |local: usize| stored(sub, local);
            let lists = f.lists(b, cx, &cell);
            let Some(first) = f.nest.loop_first(u32_of(l)) else {
                continue;
            };
            let read_only = !f.nest.loop_holds(u32_of(l), &writers);
            let parameter_stable = !f.nest.loop_holds(u32_of(l), &unscoped);
            let mut written = u32::MAX;
            let room_writes = if read_only {
                None
            } else {
                let members = lists.loop_members(u32_of(l), &writers);
                written = members
                    .iter()
                    .try_fold(0, |bits, x| scalars.get(x).map(|bit| bits | bit))
                    .unwrap_or(u32::MAX);
                let first = members.first().and_then(|x| rooms.get(x)).copied();
                first.filter(|p| members.iter().all(|x| rooms.get(x) == Some(p)))
            };
            let body = lists.loop_members(u32_of(l), &loads);
            let facts = LoopFacts {
                lists: &lists,
                defs: &defs,
                fields: &fields,
                kills: &kills,
                unscoped_kills: &unscoped_kills,
                l: u32_of(l),
                first,
                read_only,
                parameter_stable,
                written,
                room_writes,
                crosses_call: f.nest.loop_holds(u32_of(l), &calls),
                conditional: &conditional,
                cell: &cell,
            };
            decided.extend(facts.guards(&guards, &mut descending));
            let at = (f.topo.blk[l], f.topo.pos[l]);
            for (key, ty, loads) in facts.invariant_loads(&body, &mut claimed) {
                let place = (defs.local(key), defs.proj(key));
                hoists.push((u32_of(l), at, place, ty, loads));
            }
        }
    }
    let mut inserts = Vec::new();
    reads.apply(b, cx, &f.topo, &mut inserts, &mut decided);
    if !decided.is_empty() {
        let no = u32_of(b.consts.len());
        b.consts.push((Ty::BOOL, 0));
        for g in decided {
            b.data[g as usize][0] = Ref::konst(no).0;
        }
    }
    if !hoists.is_empty() || !inserts.is_empty() {
        hoist_loads(b, cx, &f.topo, hoists, inserts)?;
    }
    Ok(())
}

/// Reads each of `hoists`' places into a new local before its loop and
/// its loads from the local.
fn hoist_loads(
    b: &mut Body,
    cx: &dyn super::Cx,
    topo: &Topology,
    hoists: Vec<Hoist>,
    mut inserts: Vec<hd_tir::own::BatchInsert>,
) -> Result<(), String> {
    let n = b.len();
    for (l, (block, pos), (root, proj), ty, loads) in hoists {
        let local = super::new_local(b, ty, cx.load_name(), b.local_syn[root as usize]);
        let words = hd_tir::ir::Place {
            root: PlaceRoot::Local(LocalId::from_raw(root)),
            proj,
        }
        .words()
        .ok_or("a hoisted load's place is a bare local")?;
        let word = b.push_record(&words);
        // Insertion `k` is value `n + k` (`insert_batch`).
        let read = u32_of(n + inserts.len());
        let syn = b.syn[l as usize];
        let mode = b.data[loads[0] as usize][1];
        for (tag, data, ty) in [
            (Tag::Read, [word, mode], ty),
            (Tag::Store, [local | place::BARE_LOCAL, read], Ty::VOID),
        ] {
            inserts.push(hd_tir::own::BatchInsert {
                block,
                pos,
                tag,
                data,
                ty,
                syn,
            });
        }
        for x in loads {
            b.tags[x as usize] = Tag::Read;
            b.data[x as usize] = [local | place::BARE_LOCAL, mode];
        }
    }
    hd_tir::own::insert_batch(b, topo, &inserts).map(|_| ())
}

/// The operands `[i, n]` of `If` `x` when it is `if i >= n: panic(..)`,
/// whatever loop holds it.
pub(super) fn guard_shape(lists: &Lists<'_>, x: u32) -> Option<[u32; 2]> {
    let b = lists.b;
    if b.tags[x as usize] != Tag::If {
        return None;
    }
    let [cond, arms] = b.data[x as usize];
    let [then, NONE] = *b.record(arms) else {
        return None;
    };
    if !lists.is_op(cond, Tag::Prim, hd_tir::ir::PrimOp::Ge as u32) {
        return None;
    }
    let [i, n] = *b.record(b.data[cond as usize][1]) else {
        return None;
    };
    let then = b.record(b.data[then as usize][0]);
    then.iter().any(|&s| lists.calls_panic(s)).then_some([i, n])
}

/// Whether `x` is a copy load or a borrow of a place whose definition
/// goes through a reference: [`LoopFacts::load_key`] apart from where
/// the place's locals hold, which is per loop.
fn load_through_ref(lists: &Lists<'_>, defs: &Defs<'_>, x: u32) -> bool {
    let b = lists.b;
    let i = x as usize;
    let copy = b.data[i][1] == ReadMode::Copy as u32 && !lists.cx.tracked(b.ty[i]);
    b.tags[i] == Tag::Read
        && b.data[i][0] & place::BARE_LOCAL == 0
        && (copy || b.data[i][1] == ReadMode::Borrow as u32)
        && b.decode_place(b.data[i][0])
            .and_then(|p| defs.place(&p, x))
            .is_some_and(|d| defs.derefs(d.key) != 0)
}

/// The first instruction of the outermost loop around `at` that loop
/// `l` is outside of, or `at`: where a value read at `at` may last have
/// been read before `l` ends.
fn reach(topo: &Topology, at: u32, l: u32) -> u32 {
    let mut out = at;
    let mut lp = topo.loop_of[at as usize];
    while lp != NONE && !(topo.first[lp as usize] <= l && l <= lp) {
        out = topo.first[lp as usize];
        lp = topo.loop_of[lp as usize];
    }
    out
}

impl Lists<'_> {
    /// Whether instruction `i` may write memory a reference reaches, or
    /// run code that does: anything but a value, a control instruction, a
    /// loan marker, a store to an unaddressed local, a pure intrinsic, a
    /// panic, or a call whose callee writes nothing its caller reaches.
    pub(super) fn writes_memory(&self, i: usize) -> bool {
        let b = self.b;
        match b.tags[i] {
            Tag::Read
            | Tag::Ref
            | Tag::Prim
            | Tag::And
            | Tag::Or
            | Tag::Coerce
            | Tag::Is
            | Tag::Block
            | Tag::Scope
            | Tag::If
            | Tag::Loop
            | Tag::Break
            | Tag::Continue
            | Tag::Return
            | Tag::Unreachable
            | Tag::Match
            | Tag::SwitchTag
            | Tag::SwitchInt
            | Tag::Guard
            | Tag::ToArm
            | Tag::NewStruct
            | Tag::NewTuple
            | Tag::NewVariant
            | Tag::CopyStruct
            | Tag::RefIdentity
            | Tag::ItemRef
            | Tag::FlagSet
            | Tag::FlagClear
            | Tag::LoanBegin
            | Tag::LoanClose
            | Tag::LoanEnd
            | Tag::OwnLoans => false,
            Tag::Store => !b.stored_local(i).is_some_and(|(l, _)| {
                !self.sets.referenced[l.idx()]
                    && !(self.cell)(l.idx())
                    && b.local_flags[l.idx()] & local_flags::CAPTURED_ASSIGNED == 0
            }),
            // A callee whose write summary says it writes nothing its
            // caller reaches (#2374). A `dyn` or function value call is
            // A function-value call can run any code.
            Tag::Call => {
                let s = u32_of(i);
                !(self.calls_panic(s) || self.intrinsic(s).is_some_and(|n| PURE.contains(&&*n)))
                    && b.callee(i).is_none_or(|c| self.cx.call_writes(&c))
            }
            Tag::Intrinsic => !matches!(
                IntrinsicOp::from_u32(b.data[i][0]),
                Some(
                    IntrinsicOp::StrIndex
                        | IntrinsicOp::StrEq
                        | IntrinsicOp::ParamOwned
                        | IntrinsicOp::CellFlag
                        | IntrinsicOp::TagMap
                )
            ),
            _ => true,
        }
    }
}

impl LoopFacts<'_, '_> {
    /// Definition `d`'s key, where its root local keeps the value it had
    /// where the chain read it, from there or `from`, whichever is
    /// earlier, to the loop's end: no store changes it and no move or
    /// drop empties a place overlapping the key. Nothing writes the memory
    /// read on its way in that range either.
    fn holds(&self, d: Def, from: u32) -> Option<Key> {
        let lists = self.lists;
        let r = self.defs.local(d.key) as usize;
        let lo = |at: u32| reach(lists.topo, at, self.l).min(from);
        let stores = &lists.sets.stores[r];
        let next = stores.partition_point(|&(s, _)| s <= lo(d.root_at));
        let steady = !(lists.cell)(r)
            && lists.b.local_flags[r] & local_flags::CAPTURED_ASSIGNED == 0
            && !lists.sets.referenced[r]
            && stores.get(next).is_none_or(|&(s, _)| s > self.l)
            && !(lists.sets).emptied(lists.b, r, lo(d.root_at), self.l, || self.defs.proj(d.key));
        let read = d.mem_at == NONE
            || self.kills[self.l as usize + 1] == self.kills[lo(d.mem_at) as usize + 1];
        if !read {
            return None;
        }
        if steady {
            return Some(d.key);
        }
        // Only reads rooted inside this loop can take this path.
        // The reference is live on entry even if the loop never runs.
        // A move, an overlapping update or any real escape loses the proof.
        let init = self.fields.init[r];
        if init == NONE
            || d.root_at < self.first
            || d.root_at < init
            || (lists.cell)(r)
            || self.defs.derefs(d.key) != 1
            || !lists.dominates(init, self.l)
            || lists.sets.empties[r].first().is_some_and(|&x| x <= self.l)
        {
            return None;
        }
        let path = self.defs.proj(d.key);
        let [Proj::Field(field), Proj::Deref, ..] = path.as_slice() else {
            return None;
        };
        (!self.fields.changed.contains(&(u32_of(r), *field))
            && lists
                .cx
                .field(lists.b.local_ty[r], *field)
                .is_some_and(|ty| lists.cx.shared_ref(ty)))
        .then_some(d.key)
    }

    /// The key of the place `word` names at instruction `at`, where its
    /// definition holds from `from` to the loop's end.
    fn place_key(&self, word: u32, at: u32, from: u32) -> Option<Key> {
        let p = self.lists.b.decode_place(word)?;
        self.holds(self.defs.place(&p, at)?, from)
    }

    /// The key of copy load `x` through a reference, read where no local
    /// on its way changes after `from`.
    fn load_key(&self, x: u32, from: u32) -> Option<Key> {
        let b = self.lists.b;
        let i = Ref(x).as_inst()?.0 as usize;
        // A borrow counts nothing, and its place does not change in the
        // loop, so a counted pointer's borrow leaves it as a copy does.
        let copy = b.data[i][1] == ReadMode::Copy as u32 && !self.lists.cx.tracked(b.ty[i]);
        if b.tags[i] != Tag::Read
            || b.data[i][0] & place::BARE_LOCAL != 0
            || !(copy || b.data[i][1] == ReadMode::Borrow as u32)
        {
            return None;
        }
        self.place_key(b.data[i][0], x, from)
            .filter(|&k| self.defs.derefs(k) != 0)
    }

    /// The loop's copy loads through a reference whose place nothing in
    /// the loop changes, grouped by place, with each group's type. A
    /// group's base local holds its value where the loop starts.
    fn invariant_loads(&self, body: &[u32], claimed: &mut [bool]) -> Vec<(Key, Ty, Vec<u32>)> {
        let lists = self.lists;
        let b = lists.b;
        let mut out: Vec<(Key, Ty, Vec<u32>)> = Vec::new();
        let mut groups = HashMap::default();
        for &x in body {
            if claimed[x as usize] {
                continue;
            }
            // As in LLVM MachineLICM, avoid speculative cheap reads
            // under register pressure. An inner loop or conditional
            // may never demand a value that would stay live across
            // every call. Reconsider the read at its own loop instead.
            if self.crosses_call && lists.topo.loop_of[x as usize] != self.l {
                continue;
            }
            let Some(key) = self.load_key(x, self.first.saturating_sub(1)) else {
                continue;
            };
            if !self.ready(self.defs.local(key))
                || !self.read_only
                    && !self.frozen(key)
                    && !self.room_frozen(key)
                    && !self.disjoint(key, x as usize)
            {
                continue;
            }
            let ty = b.ty[x as usize];
            let group = groups
                .entry((key, ty, b.data[x as usize][1]))
                .or_insert_with(|| {
                    out.push((key, ty, Vec::new()));
                    out.len() - 1
                });
            out[*group].2.push(x);
        }
        // Charge the live range once per value. A conditional use of an
        // already demanded load costs no extra live-in. This also covers
        // a conditional use before the first unconditional one. Preserve
        // order and keep different read modes in separate groups.
        out.retain(|(_, _, loads)| {
            if self.crosses_call && loads.iter().all(|&x| self.conditional[x as usize]) {
                return false;
            }
            for &x in loads {
                claimed[x as usize] = true;
            }
            true
        });
        out
    }

    /// A shared parameter stable under this loop's scoped writers. Its
    /// identity alone does not exclude global, pointer or captured writes.
    fn frozen(&self, key: Key) -> bool {
        self.parameter_stable && self.shared_formal(key)
    }

    fn disjoint(&self, key: Key, i: usize) -> bool {
        let b = self.lists.b;
        if self.written == u32::MAX
            || b.data[i][1] != ReadMode::Copy as u32
            || !self.shared_formal(key)
        {
            return false;
        }
        match scalar_bit(b.ty[i]) {
            Some(bit) => self.written & bit == 0,
            None => {
                self.written & (1 << Prim::Usize as u32) == 0
                    && self.lists.cx.room_pointer(b, b.data[i][0])
            }
        }
    }

    fn shared_formal(&self, key: Key) -> bool {
        let b = self.lists.b;
        let k = self.defs.local(key) as usize;
        self.defs.derefs(key) == 1
            && self.defs.proj(key).first() == Some(&Proj::Deref)
            && self.lists.cx.shared_ref(b.local_ty[k])
            && super::load_reuse::fixed(b, self.lists.sets, self.cell, k)
    }

    /// A header parameter's place whose room is all this loop writes. Its
    /// own fields stay as they are: the room never holds them.
    fn room_frozen(&self, key: Key) -> bool {
        let k = self.defs.local(key);
        self.room_writes == Some(k)
            && self.defs.derefs(key) == 1
            && self.defs.proj(key).first() == Some(&Proj::Deref)
            && super::load_reuse::fixed(self.lists.b, self.lists.sets, self.cell, k as usize)
    }

    /// Whether local `k` holds a value where the loop starts: a parameter,
    /// or a store dominates the loop.
    fn ready(&self, k: u32) -> bool {
        let lists = self.lists;
        lists.b.local_flags[k as usize] & local_flags::PARAM != 0
            || self.fields.init[k as usize] != NONE
                && lists.dominates(self.fields.init[k as usize], self.l)
            || lists.sets.stores[k as usize]
                .iter()
                .any(|&(s, _)| lists.dominates(s, self.l))
    }

    /// The loop's guards `if i >= n: panic` that its test `i < m` decides,
    /// `n` and `m` the same value or loads of one unchanged place: each
    /// guard's `If`, of the body's `marked` ones ([`guard_shape`]).
    fn guards(&self, marked: &[(u32, u32)], desc: &mut HashMap<u32, Option<Down>>) -> Vec<u32> {
        let lists = self.lists;
        if marked.is_empty() || !lists.nest.loop_holds(self.l, marked) {
            return Vec::new();
        }
        let Some(ind) = lists.induction(self.l) else {
            return Vec::new();
        };
        // The bound's place, unchanged from its load through the loop:
        // nothing between writes memory, or the place is frozen. A load
        // before the loop reaches it again through each enclosing loop the
        // load is outside of, so that loop's whole body lies between: a
        // `pop` after the inner loop runs before its next entry (#3097).
        let bound = Ref(ind.len).as_inst().and_then(|len| {
            let len = len.0;
            let (lo, hi) = if len < self.first {
                let end = super::load_reuse::range_end(lists.topo, len, self.first);
                (len, end.max(self.first))
            } else {
                (self.first, len)
            };
            let key = self.load_key(ind.len, lo)?;
            // A bound saved before entry must be from this enclosing
            // trip with no intervening writer. Room stores inside this
            // loop cannot change the owning header.
            let room = self.room_frozen(key)
                && (lists.in_loop(len, self.l)
                    || (lists.topo.loop_of[len as usize] == lists.topo.loop_of[self.l as usize]
                        && lists.computed_before(len, self.l)
                        && self.kills[len as usize] == self.kills[self.first as usize]));
            (room
                || self.read_only && self.kills[lo as usize] == self.kills[hi as usize + 1]
                || self.frozen(key)
                    && self.unscoped_kills[lo as usize] == self.unscoped_kills[hi as usize + 1])
                .then_some(key)
        });
        // A loop that writes memory decides only by a frozen bound, and
        // only for an induction no reference reaches, which no write
        // through one can change.
        if !self.read_only
            && (bound.is_none()
                || matches!(ind.current,
            super::Counter::Local(local) if lists.sets.referenced[local]))
        {
            return Vec::new();
        }
        (lists.loop_members(self.l, marked).into_iter())
            .filter(|&x| lists.guarded_by(&ind, x) && self.decides(&ind, bound.as_ref(), x, desc))
            .collect()
    }

    /// Whether `If` `x` is a guard `if i >= n: panic` that `ind` and the
    /// bound's key decide.
    fn decides(
        &self,
        ind: &Induction,
        bound: Option<&Key>,
        x: u32,
        desc: &mut HashMap<u32, Option<Down>>,
    ) -> bool {
        let lists = self.lists;
        let Some([i, n]) = guard_shape(lists, x) else {
            return false;
        };
        if lists.induction_index(ind, i) {
            // A nested traversal's outer index is invariant there. Leave
            // its room check to Wasm rotation, which checks once at entry
            // and moves the traversal test onto the backedge.
            if self.room_writes.is_some() && lists.topo.loop_of[x as usize] != self.l {
                return false;
            }
        } else if !self.descends(ind, i, desc) {
            return false;
        }
        let n = lists.source(n);
        n == ind.len
            || bound
                .is_some_and(|k| self.load_key(n, self.first.saturating_sub(1)).as_ref() == Some(k))
    }

    /// LLVM `IndVarSimplify`'s monotone range argument: a private usize
    /// initialized from the outer trip's checked index can only shrink by
    /// one on a positive edge. Its upper bound also holds after the loop.
    /// The predecessor additionally needs that edge before the update.
    fn descends(
        &self,
        outer: &Induction,
        index: u32,
        cache: &mut HashMap<u32, Option<Down>>,
    ) -> bool {
        let ls = self.lists;
        let b = ls.b;
        let counters = ls.facts.counters(b);
        let x = counters.source(index);
        let Some(row) = Ref(x).as_inst() else {
            return false;
        };
        let prev = ls.minus_one_of(x).map(|a| counters.source(a));
        let read = prev.unwrap_or(x);
        let Some(super::Counter::Local(k)) = counters.place(b, read) else {
            return false;
        };
        let &[(init, seed), (step, _)] = &ls.sets.stores[k] else {
            return false;
        };
        let inner = ls.topo.loop_of[step as usize];
        if inner == NONE
            || ls.topo.loop_of[inner as usize] != self.l
            || ls.topo.loop_of[init as usize] != self.l
            || !ls.dominates(init, inner)
            || !ls.guarded_by(outer, init)
            || !ls.induction_index(outer, seed)
            || !ls.dominates(init, read)
        {
            return false;
        }
        let Some(down) = cache
            .entry(inner)
            .or_insert_with(|| down_counter(ls, inner))
        else {
            return false;
        };
        if down.local != k {
            return false;
        }
        prev.is_none()
            || (ls.topo.loop_of[row.0 as usize] == inner
                && ls.topo.loop_of[read as usize] == inner
                && ls.after_test(down.test, down.outcome, read)
                && ls.dominates(read, step))
    }
}

struct Down {
    local: usize,
    test: u32,
    outcome: bool,
}

/// The only update reads the counter after the positive test and
/// before the store. Both are in the same loop, so no other execution
/// of that store can invalidate the positive fact on this path.
fn down_counter(ls: &Lists<'_>, inner: u32) -> Option<Down> {
    let b = ls.b;
    let (test, exit) = ls.loop_guard(inner)?;
    let c = ls.facts.counters(b);
    let current = c.source(ls.positive_operand(b.data[test as usize][0], !exit)?);
    let super::Counter::Local(k) = c.place(b, current)? else {
        return None;
    };
    let &[_, (step, value)] = &ls.sets.stores[k] else {
        return None;
    };
    let sub = c.source(value);
    let read = c.source(ls.minus_one_of(sub)?);
    (ls.plain_index_local(k)
        && ls.topo.loop_of[current as usize] == inner
        && ls.topo.loop_of[step as usize] == inner
        && ls.topo.loop_of[read as usize] == inner
        && c.place(b, read) == Some(super::Counter::Local(k))
        && ls.after_test(test, !exit, read)
        && ls.dominates(read, sub)
        && ls.dominates(sub, step))
    .then_some(Down {
        local: k,
        test,
        outcome: !exit,
    })
}

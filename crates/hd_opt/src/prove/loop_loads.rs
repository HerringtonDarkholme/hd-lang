//! Loads hoisted out of read-only loops, and bounds guards a dominating
//! loop test decides (#2368). Both run in release, after the list proofs.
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
//! A loop with only plain stores through mutable borrowed parameters,
//! and uniqueness checks of such a parameter's place, which replace only
//! that header ([`super::load_reuse::check_scoped`]), may still give up
//! loads through a shared borrowed parameter. The
//! pairwise parameter guarantee (`ref.excl.params.disjoint`) separates
//! those accesses. It does not exclude global, counted-pointer or
//! captured writes: such writers, opaque calls and possible finalizers
//! invalidate the read. This is LLVM `ScopedNoAliasAA`'s scoped model,
//! rather than a whole-call no-write promise for every shared reference.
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
//! element or a payload, so it reads valid memory. It goes before the
//! loop's waiting hoisted checks, which must stand right before the loop.
//! A check may replace its place's buffer, so a load whose place it may
//! reach stays in the loop: only one that parts from every check's place
//! at a field, through the same local, leaves.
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
//! An element prefix (#2935): an access `a[i][k]` whose list place and
//! index `i` such a loop never changes reads the row `a[i]` once before
//! the loop into a new local, and the access then reads `row[k]`. The
//! prefix runs from the place's root through each element whose index is
//! a constant, a value made before the loop or a local the loop never
//! writes, and the fields after it; it stops before an element whose
//! index changes, and before a dereference or payload after an element,
//! which may read memory valid only where the access runs. Its read
//! before the loop first tests each element's index against its list's
//! length and sets a flag when all hold, so nothing is read out of bounds,
//! even by a loop that runs no iteration. The check stays where the access
//! stands: the access tests the flag, and the failing arm reads the prefix
//! there, checked, so a bad index panics at the same access, line and
//! order as before. LLVM's LICM hoists a load only where it is safe to
//! speculate (`isSafeToSpeculativelyExecute`) or must run
//! (`isGuaranteedToExecute`), and its `LoopPredication` widens a guard into
//! the preheader with a deoptimization behind it. Here the bounds tests
//! make the read safe to speculate, and the flag test and its checked read
//! stand in for the deoptimization, so neither a rotated loop nor an entry
//! test is needed, and an access in a branch leaves too. An access its
//! group's first access dominates tests no flag: that one already would
//! have panicked. The prefix's place, like a load's, must part from every
//! waiting check's, and one rooted at a value made before the loop needs
//! none waiting. An index computed in the loop stays: its arithmetic may
//! panic on overflow in a build that checks it.
//!
//! Cost: one census of the body's instructions marks, by preorder number,
//! the ones that may write memory, the loads through a reference, the
//! reads with an element and the guards of a panicking bounds test. A loop is read-only when no writer
//! falls in its body's interval, a binary search per block it runs, and
//! it walks only its marked loads, and its marked guards when its test
//! is an induction's, as `Lists::loop_accesses` does: O(n + Σ marked
//! members per loop), not every instruction of a nest per enclosing loop.
//! Each definition a key follows is computed once ([`super::places`]).
//! The scoped-writer census adds O(n) storage and at most two destination queries
//! per store; prefix counts answer intervening writes without rescanning.
//! A marked read costs one walk of its place's words; the rows an element
//! prefix adds are linear in its steps and its accesses, and they are
//! spliced in by one renumbering.

use super::places::{Def, Defs, Key};
use super::{Induction, Lists, Topology};
use hd_base::{LocalId, NodeIdx, SliceSort as _};
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Root, Tag, local_flags, place,
    u32_of,
};
use hd_types::Ty;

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

/// Where an element prefix starts (#2935): a place through a local that
/// holds across the loop, or a value made before the loop.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Base {
    Place(Key),
    Value(u32),
}

/// An element index the loop never changes: a constant or a value made
/// before the loop, used as it is, or a local the loop never writes, read
/// again before it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Index {
    Word(u32),
    Local(u32),
}

/// A step of an element prefix after its base: an element at an
/// invariant index, or a field.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Step {
    Elem(Index),
    Field(u32),
}

/// An access's element prefix: its base, steps, the type after each, read
/// mode, and the number of the place's step words it covers.
type Prefix = (Base, Vec<Step>, Vec<Ty>, u32, u32);

/// An element prefix leaving its loop (#2935): the statement its read goes
/// before, its base as a local and steps or a value, its steps and the type
/// after each (the base's first), its read mode, the syntax of its loop,
/// and its accesses, each with the number of its place's step words the
/// prefix covers and whether it keeps a test of the prefix's flag.
struct ElemHoist {
    before: u32,
    base: Result<(u32, Vec<Proj>), u32>,
    steps: Vec<Step>,
    tys: Vec<Ty>,
    mode: u32,
    syn: NodeIdx,
    loads: Vec<(u32, u32, bool)>,
}

/// One loop's facts.
struct LoopFacts<'a, 'b> {
    lists: &'a Lists<'b>,
    defs: &'a Defs<'b>,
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
    /// Whether every writer in the loop is a plain store through a
    /// distinct mutable borrowed parameter, or there are no writers.
    parameter_stable: bool,
    /// Whether a local lives in a cell or slot of the loop's sub-body.
    cell: &'a dyn Fn(usize) -> bool,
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
    // `kills[i]`: how many instructions before `i` may write memory.
    let mut kills = vec![0u32; b.len() + 1];
    let mut unscoped_kills = vec![0u32; b.len() + 1];
    let mut decided = Vec::new();
    let mut hoists: Vec<Hoist> = Vec::new();
    let mut elems: Vec<ElemHoist> = Vec::new();
    {
        let plain = |i: usize| -> bool {
            let sub = f.topo.sub[i];
            let cell = |local: usize| stored(sub, local);
            !f.lists(b, cx, &cell).writes_memory(i)
        };
        // Each pairs an instruction with its preorder number, sorted.
        let (mut writers, mut loads, mut guards) = (Vec::new(), Vec::new(), Vec::new());
        let mut unscoped = Vec::new();
        let mut accesses = Vec::new();
        for i in 0..b.len() {
            let kill = !plain(i);
            kills[i + 1] = kills[i] + u32::from(kill);
            let cell = |local: usize| stored(f.topo.sub[i], local);
            let lists = f.lists(b, cx, &cell);
            let scoped = kill
                && (super::load_reuse::store_key(&lists, &defs, i)
                    .is_some_and(|(_, scoped)| scoped)
                    || super::load_reuse::check_scoped(&lists, &defs, i));
            unscoped_kills[i + 1] = unscoped_kills[i] + u32::from(kill && !scoped);
            let (x, e) = (u32_of(i), f.nest.entry(u32_of(i)));
            if e == NONE {
                continue;
            }
            let in_loop = f.topo.loop_of[i] != NONE;
            if kill {
                writers.push((e, x));
                if !scoped {
                    unscoped.push((e, x));
                }
            } else if in_loop && load_through_ref(&lists, &defs, x) {
                loads.push((e, x));
            } else if in_loop && guard_shape(&lists, x).is_some() {
                guards.push((e, x));
            } else if in_loop
                && b.tags[i] == Tag::Read
                && b.data[i][1] != ReadMode::Move as u32
                && b.view(b.data[i][0]).kinds(b).1
            {
                accesses.push((e, x));
            }
        }
        writers.sort_stable();
        unscoped.sort_stable();
        loads.sort_stable();
        guards.sort_stable();
        accesses.sort_stable();
        let mut claimed = vec![false; b.len()];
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
            let body = lists.loop_members(u32_of(l), &loads);
            let facts = LoopFacts {
                lists: &lists,
                defs: &defs,
                kills: &kills,
                unscoped_kills: &unscoped_kills,
                l: u32_of(l),
                first,
                read_only,
                parameter_stable,
                cell: &cell,
            };
            decided.extend(facts.guards(&guards));
            // The loop's waiting checks run between its hoisted reads and
            // it, and one may replace its place's buffer: a load moves
            // above them only where its place is apart from theirs.
            let (at, checks) = lists.waiting(u32_of(l));
            let from = first.saturating_sub(1);
            let written: Option<Vec<Key>> = checks
                .iter()
                .map(|&u| facts.place_key(b.data[u as usize][0], u, from))
                .collect();
            for (key, ty, loads) in facts.invariant_loads(&body, &mut claimed) {
                if written
                    .as_ref()
                    .is_some_and(|w| w.iter().all(|&c| facts.parts(c, key)))
                {
                    let place = (defs.local(key), defs.proj(key));
                    hoists.push((u32_of(l), at, place, ty, loads));
                } else {
                    // An inner loop's own position may still take it.
                    for x in loads {
                        claimed[x as usize] = false;
                    }
                }
            }
            let members = lists.loop_members(u32_of(l), &accesses);
            for (base, mut h) in facts.invariant_elems(&members, &mut claimed) {
                let place = match base {
                    Base::Place(key) => (written
                        .as_ref()
                        .is_some_and(|w| w.iter().all(|&c| facts.parts(c, key))))
                    .then(|| Ok((defs.local(key), defs.proj(key)))),
                    Base::Value(v) => checks.is_empty().then_some(Err(v)),
                };
                if let Some(place) = place {
                    h.base = place;
                    h.before = b.record(b.data[at.0 as usize][0])[at.1 as usize];
                    elems.push(h);
                } else {
                    for &(x, _, _) in &h.loads {
                        claimed[x as usize] = false;
                    }
                }
            }
        }
    }
    if !decided.is_empty() {
        let no = u32_of(b.consts.len());
        b.consts.push((Ty::BOOL, 0));
        for g in decided {
            b.data[g as usize][0] = Ref::konst(no).0;
        }
    }
    if !hoists.is_empty() {
        let new_of = hoist_loads(b, cx, &f.topo, hoists)?;
        let at = |x: &mut u32| *x = new_of[*x as usize];
        for h in &mut elems {
            at(&mut h.before);
            if let Err(v) = &mut h.base {
                at(v);
            }
            for s in &mut h.steps {
                if let Step::Elem(Index::Word(w)) = s
                    && Ref(*w).as_inst().is_some()
                {
                    at(w);
                }
            }
            h.loads.iter_mut().for_each(|(x, _, _)| at(x));
        }
    }
    if elems.is_empty() {
        return Ok(());
    }
    hoist_elems(b, cx, &elems)
}

/// Reads each of `hoists`' places into a new local before its loop and
/// its loads from the local; the old-to-new instruction numbers.
fn hoist_loads(
    b: &mut Body,
    cx: &dyn super::Cx,
    topo: &Topology,
    hoists: Vec<Hoist>,
) -> Result<Vec<u32>, String> {
    let n = b.len();
    let mut inserts = Vec::new();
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
    hd_tir::own::insert_batch(b, topo, &inserts)
}

/// Appends a row and returns it; `anchor` is its line-table anchor.
fn push(b: &mut Body, tag: Tag, data: [u32; 2], ty: Ty, syn: NodeIdx, anchor: u32) -> u32 {
    b.tags.push(tag);
    b.data.push(data);
    b.ty.push(ty);
    b.syn.push(syn);
    if !b.anchors.is_empty() {
        b.anchors.push(anchor);
    }
    u32_of(b.len() - 1)
}

/// Reads each element prefix of `hoists` before its loop, under a test of
/// each of its elements' index, which sets a flag (#2935): no element is
/// read out of bounds, even by a loop that runs no iteration. Each access
/// then starts at the read, after a test of the flag whose failing arm
/// reads the prefix where the access stands, so a panic comes where and
/// when it did. New rows are appended in evaluation order, each group
/// listed before a statement and numbered before its first instruction,
/// and the body renumbered once ([`hd_tir::own::reorder`]).
///
/// # Errors
/// A malformed body that the renumbering refuses.
fn hoist_elems(b: &mut Body, cx: &dyn super::Cx, hoists: &[ElemHoist]) -> Result<(), String> {
    let topo = Topology::new(b);
    let n = b.len();
    super::scans(n);
    let konst = |b: &mut Body, on: bool| {
        b.consts.push((Ty::BOOL, u64::from(on)));
        Ref::konst(u32_of(b.consts.len() - 1)).0
    };
    let (off, on) = (konst(b, false), konst(b, true));
    let (bare, borrow) = (place::BARE_LOCAL, ReadMode::Borrow as u32);
    let elem = place::PROJ_ELEM | place::ELEM_UNCHECKED;
    // Per group: the statement it goes before, its rows, its statements.
    let mut groups: Vec<(u32, std::ops::Range<u32>, Vec<u32>)> = Vec::new();
    for h in hoists {
        let (syn, start, ty) = (h.syn, u32_of(b.len()), h.tys[h.tys.len() - 1]);
        // New rows run at the source position of the statement they stand
        // before, and take its line-table anchor (`hd_tir::own::splice`).
        let at = b.anchors.get(h.before as usize).copied().unwrap_or(NONE);
        let flag = super::new_local(b, Ty::BOOL, cx.load_name(), syn);
        let local = super::new_local(b, ty, cx.load_name(), syn);
        let mut level = vec![push(b, Tag::Store, [flag | bare, off], Ty::VOID, syn, at)];
        let mut cur = match &h.base {
            Ok((root, proj)) => {
                let words = hd_tir::ir::Place {
                    root: PlaceRoot::Local(LocalId::from_raw(*root)),
                    proj: proj.clone(),
                }
                .words()
                .map_or(*root | bare, |w| b.push_record(&w));
                let read = push(b, Tag::Read, [words, borrow], h.tys[0], syn, at);
                level.push(read);
                read
            }
            Err(v) => *v,
        };
        // Each element's test opens a block the steps after it run in.
        let (mut levels, mut tests, mut k) = (Vec::new(), Vec::new(), 0);
        while let Some(&Step::Elem(ix)) = h.steps.get(k) {
            let ix = match ix {
                Index::Word(w) => w,
                Index::Local(l) => {
                    let data = [l | bare, ReadMode::Copy as u32];
                    let read = push(b, Tag::Read, data, super::usize_ty(), syn, at);
                    level.push(read);
                    read
                }
            };
            let op = [IntrinsicOp::ListLen as u32, b.push_record(&[cur])];
            let len = push(b, Tag::Intrinsic, op, super::usize_ty(), syn, at);
            let op = [PrimOp::Lt as u32, b.push_record(&[ix, len])];
            tests.push(push(b, Tag::Prim, op, Ty::BOOL, syn, at));
            level.push(len);
            level.push(tests[tests.len() - 1]);
            levels.push(std::mem::take(&mut level));
            let mut words = vec![place::ROOT_VALUE, cur, elem, ix];
            k += 1;
            while let Some(&Step::Field(f)) = h.steps.get(k) {
                words.push(place::PROJ_FIELD | f);
                k += 1;
            }
            let mode = if k == h.steps.len() { h.mode } else { borrow };
            let word = b.push_record(&words);
            cur = push(b, Tag::Read, [word, mode], h.tys[k], syn, at);
            level.push(cur);
        }
        level.push(push(b, Tag::Store, [local | bare, cur], Ty::VOID, syn, at));
        level.push(push(b, Tag::Store, [flag | bare, on], Ty::VOID, syn, at));
        while let (Some(mut outer), Some(test)) = (levels.pop(), tests.pop()) {
            let list = b.push_record(&level);
            let blk = push(b, Tag::Block, [list, NONE], Ty::VOID, syn, at);
            let arms = b.push_record(&[blk, NONE]);
            outer.extend([blk, push(b, Tag::If, [test, arms], Ty::VOID, syn, at)]);
            level = outer;
        }
        groups.push((h.before, start..u32_of(b.len()), level));
        for &(x, cut, tested) in &h.loads {
            let (i, syn) = (x as usize, b.syn[x as usize]);
            let at = b.anchors.get(i).copied().unwrap_or(NONE);
            let v = b.view(b.data[i][0]);
            let word = b.data[i][0] as usize;
            let (root, steps) = (word + 1..v.from as usize, v.from as usize..v.to as usize);
            if tested {
                let start = u32_of(b.len());
                let data = [flag | bare, ReadMode::Copy as u32];
                let read = push(b, Tag::Read, data, Ty::BOOL, syn, at);
                let op = [PrimOp::Not as u32, b.push_record(&[read])];
                let not = push(b, Tag::Prim, op, Ty::BOOL, syn, at);
                // The access's own prefix, checked: it panics as the access did.
                let mut words = b.extra[root.clone()].to_vec();
                words.extend_from_slice(&b.extra[steps.start..steps.start + cut as usize]);
                let word = b.push_record(&words);
                let cold = push(b, Tag::Read, [word, h.mode], ty, syn, at);
                let never = push(b, Tag::Unreachable, [NONE, NONE], Ty::NEVER, syn, at);
                let list = b.push_record(&[cold, never]);
                let blk = push(b, Tag::Block, [list, NONE], Ty::NEVER, syn, at);
                let arms = b.push_record(&[blk, NONE]);
                let test = push(b, Tag::If, [not, arms], Ty::VOID, syn, at);
                groups.push((x, start..u32_of(b.len()), vec![read, not, blk, test]));
            }
            let rest = b.extra[steps.start + cut as usize..steps.end].to_vec();
            b.data[i][0] = if rest.is_empty() {
                local | bare
            } else {
                b.push_record(&[&[place::ROOT_LOCAL, local][..], &rest].concat())
            };
        }
    }
    // Each group's statements join its statement's block before it.
    let mut by_block: hd_base::HashMap<u32, Vec<(u32, usize)>> = hd_base::HashMap::default();
    for (g, &(before, _, _)) in groups.iter().enumerate() {
        let (blk, pos) = (topo.blk[before as usize], topo.pos[before as usize]);
        by_block.entry(blk).or_default().push((pos, g));
    }
    for (blk, mut at) in by_block {
        at.sort_stable();
        let mut list = Vec::new();
        let mut next = at.iter().peekable();
        for (p, &m) in b.record(b.data[blk as usize][0]).iter().enumerate() {
            while let Some(&(_, g)) = next.next_if(|&&(q, _)| q as usize == p) {
                list.extend_from_slice(&groups[g].2);
            }
            list.push(m);
        }
        b.data[blk as usize][0] = b.push_record(&list);
    }
    // Each group's rows before its statement's first instruction.
    groups.sort_stable_by_key(|g| topo.first[g.0 as usize]);
    let mut order = Vec::with_capacity(b.len());
    let mut next = groups.iter().peekable();
    for i in 0..u32_of(n) {
        while let Some(g) = next.next_if(|g| topo.first[g.0 as usize] == i) {
            order.extend(g.1.clone());
        }
        order.push(i);
    }
    hd_tir::own::reorder(b, &order, &mut Vec::new())
}

/// The operands `[i, n]` of `If` `x` when it is `if i >= n: panic(..)`,
/// whatever loop holds it.
fn guard_shape(lists: &Lists<'_>, x: u32) -> Option<[u32; 2]> {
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
                    IntrinsicOp::ListLen
                        | IntrinsicOp::MapLen
                        | IntrinsicOp::StrIndex
                        | IntrinsicOp::StrEq
                        | IntrinsicOp::ParamOwned
                        | IntrinsicOp::CellFlag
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
        (steady && read).then_some(d.key)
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
        for &x in body {
            if claimed[x as usize] {
                continue;
            }
            let Some(key) = self.load_key(x, self.first.saturating_sub(1)) else {
                continue;
            };
            if !self.ready(self.defs.local(key)) || !self.read_only && !self.frozen(key) {
                continue;
            }
            claimed[x as usize] = true;
            let ty = b.ty[x as usize];
            match out.iter_mut().find(|(k, t, l)| {
                *k == key && *t == ty && b.data[l[0] as usize][1] == b.data[x as usize][1]
            }) {
                Some((_, _, loads)) => loads.push(x),
                None => out.push((key, ty, vec![x])),
            }
        }
        out
    }

    /// Whether waiting check `c`'s place parts from `key`'s: at a field of
    /// one local ([`Defs::apart`]), or as places through two distinct
    /// [`super::load_reuse::fixed`] reference parameters, the check's
    /// mutable, which never overlap (`ref.excl.params.disjoint`). A check
    /// replaces only its own header.
    fn parts(&self, c: Key, key: Key) -> bool {
        let (lists, defs) = (self.lists, self.defs);
        let b = lists.b;
        let k = defs.local(key) as usize;
        defs.apart(c, key)
            || (defs.local(c) != defs.local(key)
                && super::load_reuse::mutable_param_place(lists, defs, c)
                && defs.derefs(key) == 1
                && defs.proj(key).first() == Some(&Proj::Deref)
                && (lists.cx.shared_ref(b.local_ty[k]) || lists.cx.mutable_ref(b.local_ty[k]))
                && super::load_reuse::fixed(b, lists.sets, self.cell, k))
    }

    /// A shared parameter stable under this loop's scoped writers. Its
    /// identity alone does not exclude global, pointer or captured writes.
    fn frozen(&self, key: Key) -> bool {
        let b = self.lists.b;
        let k = self.defs.local(key) as usize;
        self.parameter_stable
            && self.defs.derefs(key) == 1
            && self.defs.proj(key).first() == Some(&Proj::Deref)
            && self.lists.cx.shared_ref(b.local_ty[k])
            && super::load_reuse::fixed(b, self.lists.sets, self.cell, k)
    }

    /// Whether local `k` holds a value where the loop starts: a parameter,
    /// or a store dominates the loop.
    fn ready(&self, k: u32) -> bool {
        let lists = self.lists;
        lists.b.local_flags[k as usize] & local_flags::PARAM != 0
            || lists.sets.stores[k as usize]
                .iter()
                .any(|&(s, _)| lists.dominates(s, self.l))
    }

    /// Index word `w` when the loop never changes it: a `usize` constant,
    /// a value made before the loop, or a copy of a local that holds from
    /// before the loop to its end ([`Self::holds`]).
    fn index(&self, w: u32) -> Option<Index> {
        let lists = self.lists;
        let b = lists.b;
        if lists.ty_of(w) != super::usize_ty() {
            return None;
        }
        let Some(r) = Ref(w).as_inst().map(|r| r.0) else {
            return Some(Index::Word(w));
        };
        if !lists.in_loop(r, self.l) {
            return lists.dominates(r, self.l).then_some(Index::Word(w));
        }
        let k = b.local_read(r as usize)?.raw();
        (b.data[r as usize][1] != ReadMode::Move as u32
            && self.ready(k)
            && self
                .place_key(b.data[r as usize][0], r, self.first.saturating_sub(1))
                .is_some())
        .then_some(Index::Local(k))
    }

    /// The type after step `p` from a place of type `t`.
    fn ty_after(&self, t: Ty, p: Proj) -> Option<Ty> {
        let cx = self.lists.cx;
        match p {
            Proj::Deref => cx.ref_target(t).map(|(t, _)| t),
            Proj::Field(k) => cx.field(t, k),
            Proj::Elem(_) => cx.elem(t),
            Proj::Variant(_) => None,
        }
    }

    /// The prefix of access `x`'s place the loop never changes, up to and
    /// past its first element: its base, steps and their types, its read
    /// mode, and how many of the place's step words it covers. It ends at
    /// the place's end, at an element whose index changes, or before a
    /// dereference or payload after an element, which may read memory
    /// only valid where the access runs; its value is then a list or a
    /// reference.
    fn elem_prefix(&self, x: u32) -> Option<Prefix> {
        let lists = self.lists;
        let b = lists.b;
        let v = b.view(b.data[x as usize][0]);
        let words = &b.extra[v.from as usize..v.to as usize];
        super::scans(words.len());
        // Before the first element, each step is one word.
        let head = words
            .iter()
            .position(|&w| w & place::PROJ_KIND == place::PROJ_ELEM)?;
        let from = self.first.saturating_sub(1);
        let (base, mut ty) = match v.root {
            Root::Value(r) if head == 0 && !lists.in_loop(r, self.l) => {
                (lists.dominates(r, self.l)).then_some((Base::Value(r), b.ty[r as usize]))?
            }
            Root::Local(_) | Root::Value(_) => {
                let mut p = b.decode_place(b.data[x as usize][0])?;
                p.proj.truncate(head);
                let key = self.holds(self.defs.place(&p, x)?, from)?;
                let mut ty = b.local_ty[self.defs.local(key) as usize];
                for step in self.defs.proj(key) {
                    ty = self.ty_after(ty, step)?;
                }
                (Base::Place(key), ty)
            }
            _ => return None,
        };
        let holds = match base {
            Base::Place(key) => {
                self.ready(self.defs.local(key)) && (self.read_only || self.frozen(key))
            }
            Base::Value(_) => self.read_only,
        };
        if !holds {
            return None;
        }
        let (mut steps, mut tys, mut at) = (Vec::new(), vec![ty], head);
        while let Some(&w) = words.get(at) {
            let (step, proj, next) = match w & place::PROJ_KIND {
                place::PROJ_ELEM => match self.index(*words.get(at + 1)?) {
                    Some(ix) => (Step::Elem(ix), Proj::Elem(Ref(NONE)), at + 2),
                    None => break,
                },
                place::PROJ_FIELD => {
                    let k = w & place::PROJ_INDEX;
                    (Step::Field(k), Proj::Field(k), at + 1)
                }
                _ => break,
            };
            ty = self.ty_after(ty, proj)?;
            steps.push(step);
            tys.push(ty);
            at = next;
        }
        let tracked = lists.cx.tracked(ty);
        let mode = match words.get(at) {
            // The whole place: the access's own read, as a load through a
            // reference is.
            None => {
                let mode = b.data[x as usize][1];
                (mode == ReadMode::Borrow as u32 || mode == ReadMode::Copy as u32 && !tracked)
                    .then_some(mode)?
            }
            Some(&w) if w & place::PROJ_KIND == place::PROJ_VARIANT => return None,
            Some(_) if tracked => ReadMode::Borrow as u32,
            Some(_) => ReadMode::Copy as u32,
        };
        (!steps.is_empty()).then_some((base, steps, tys, mode, u32_of(at)))
    }

    /// The loop's accesses whose element prefix it never changes, grouped
    /// by prefix ([`Self::elem_prefix`]); each access after the group's
    /// first that the first dominates needs no flag test of its own.
    fn invariant_elems(&self, body: &[u32], claimed: &mut [bool]) -> Vec<(Base, ElemHoist)> {
        let b = self.lists.b;
        let mut out: Vec<(Base, ElemHoist)> = Vec::new();
        let mut group = hd_base::HashMap::default();
        for &x in body {
            if claimed[x as usize]
                || self.lists.topo.sub[x as usize] != self.lists.topo.sub[self.l as usize]
            {
                continue;
            }
            let Some((base, steps, tys, mode, cut)) = self.elem_prefix(x) else {
                continue;
            };
            claimed[x as usize] = true;
            let k = *group.entry((base, steps.clone(), mode)).or_insert_with(|| {
                out.push((
                    base,
                    ElemHoist {
                        before: NONE,
                        base: Err(NONE),
                        steps,
                        tys,
                        mode,
                        syn: b.syn[self.l as usize],
                        loads: Vec::new(),
                    },
                ));
                out.len() - 1
            });
            let loads = &mut out[k].1.loads;
            let tested = loads
                .first()
                .is_none_or(|&(g, _, _)| !self.lists.dominates(g, x));
            loads.push((x, cut, tested));
        }
        out
    }

    /// The loop's guards `if i >= n: panic` that its test `i < m` decides,
    /// `n` and `m` the same value or loads of one unchanged place: each
    /// guard's `If`, of the body's `marked` ones ([`guard_shape`]).
    fn guards(&self, marked: &[(u32, u32)]) -> Vec<u32> {
        let lists = self.lists;
        let Some((test, false)) = lists.loop_guard(self.l) else {
            return Vec::new();
        };
        let Some(ind) = lists.induction(self.l, test) else {
            return Vec::new();
        };
        // The bound's place, unchanged from its load through the loop:
        // nothing between writes memory, or the place is frozen.
        let bound = Ref(ind.len).as_inst().and_then(|len| {
            let len = len.0;
            let (lo, hi) = (len.min(self.first), len.max(self.first));
            let key = self.load_key(ind.len, lo)?;
            (self.read_only && self.kills[lo as usize] == self.kills[hi as usize + 1]
                || self.frozen(key)
                    && self.unscoped_kills[lo as usize] == self.unscoped_kills[hi as usize + 1])
                .then_some(key)
        });
        // A loop that writes memory decides only by a frozen bound, and
        // only for an induction no reference reaches, which no write
        // through one can change.
        if !self.read_only && (bound.is_none() || lists.sets.referenced[ind.current]) {
            return Vec::new();
        }
        (lists.loop_members(self.l, marked).into_iter())
            .filter(|&x| lists.after_test(test, x) && self.decides(&ind, bound.as_ref(), x))
            .collect()
    }

    /// Whether `If` `x` is a guard `if i >= n: panic` that `ind` and the
    /// bound's key decide.
    fn decides(&self, ind: &Induction, bound: Option<&Key>, x: u32) -> bool {
        let lists = self.lists;
        let Some([i, n]) = guard_shape(lists, x) else {
            return false;
        };
        if !lists.induction_index(ind, i, x) {
            return false;
        }
        let n = lists.source(n);
        n == ind.len
            || bound
                .is_some_and(|k| self.load_key(n, self.first.saturating_sub(1)).as_ref() == Some(k))
    }
}

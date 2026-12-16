//! Late operand reads, before insertion: a call's or a construction's
//! operand that reads a local's place, or takes a reference to it, moves to
//! just before its consumer when a later operand reads the same local and
//! nothing in between can change it.
//!
//! `m.at(m.infos[i].position)` reads `m` for the receiver first, then
//! `m.infos` for the argument. Left in that order, the receiver read is
//! not the local's last access, so it copies `m` (a count of each of its
//! collections) or takes a counted reference, where
//! `p := m.infos[i].position; m.at(p)` moves it or takes the local's own
//! count. A read of a place has no effect, so reading it after the other
//! operands gives the same value when nothing between them stores to the
//! local, references it, or can reach it through memory, a call or a
//! suspension. The moved read keeps its place word, type and syntax node;
//! the body is rebuilt once ([`splice`]) and insertion then sees the
//! operands in that order.
//!
//! What it is for: with the copy, a `mut self` callee finds its collections
//! shared and clones them. `s = s.step(s.items.len())` over 320,000 rounds,
//! with `step` not inlined, runs in 0.27 s with this pass and 6.7 s without.
//!
//! The read's place is the local or a field path of it: a dereference
//! reads memory a call may change, so it stays where it is.
//!
//! A shared reference to the local between them is a read, not a change:
//! nothing writes a place through a `&`, so the local holds the same value
//! after its loan, and a call it is lent to cannot change it either.
//! `counts[word] = counts.get(&word).copied().unwrap_or(0) + 1` reads
//! `word` for the key, then lends it to `get`. The key's read is then
//! its last access, so it moves instead of taking a count. Swift's
//! `CanonicalizeOSSALifetime` treats a borrow as a use that ends before a
//! later consuming use in the same way. Only a `&mut`, or a closure that
//! shares the local, may change it.

use super::{Loc, Operand, OwnCx, Role, operands, splice, tracked};
use crate::ir::{
    Body, CaptureMode, IntrinsicOp, NONE, ReadMode, Root, Tag, Topology, place, ref_word, u32_of,
};

/// The pass's tables, reused across bodies.
#[derive(Default)]
pub(crate) struct Tables {
    ops: Vec<Operand>,
    /// How many operands name each instruction's value, counted once a
    /// body has a candidate.
    uses: Vec<u32>,
    /// (read, consumer, operand position) of each read that moves.
    found: Vec<(u32, u32, Loc)>,
    /// Per instruction, counted with `uses`: the `LoanBegin` that names it,
    /// or `NONE`.
    lent: Vec<u32>,
    /// Per local, counted once a candidate needs it: how many `Ref`s are
    /// rooted at it, plus one for a shared capture.
    reach: Vec<u32>,
    /// The root of each read's chain ([`Body::read_roots`]), built once a
    /// body has a read to check.
    roots: Vec<Root>,
}

/// Moves each operand read that qualifies to just before its consumer.
/// Builds and rebuilds nothing for a body with none.
pub(crate) fn run(
    b: &mut Body,
    topo: &mut Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) -> Result<(), String> {
    t.uses.clear();
    t.found.clear();
    t.reach.clear();
    t.roots.clear();
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..b.len() {
        if !matches!(
            b.tags[i],
            Tag::Call
                | Tag::CallValue
                | Tag::Intrinsic
                | Tag::NewStruct
                | Tag::NewVariant
                | Tag::NewTuple
        ) {
            continue;
        }
        operands(b, i, &mut ops);
        for &op in &ops {
            let v = op.value as usize;
            if !matches!(op.role, Role::Arg(_) | Role::Consume) || v >= i || !tracked(b, cx, v) {
                continue;
            }
            let Some(l) = field_path_local(b, v) else {
                continue;
            };
            if !clear_between(b, l, v, i, t) {
                continue;
            }
            if t.uses.is_empty() {
                count_uses(b, &mut t.ops, &mut t.uses);
                t.lent.clear();
                t.lent.resize(b.len(), NONE);
                for x in 0..b.len() {
                    if b.tags[x] == Tag::LoanBegin {
                        t.lent[b.data[x][0] as usize] = u32_of(x);
                    }
                }
            }
            if t.uses[v] == 1 {
                t.found.push((u32_of(v), u32_of(i), op.at));
            }
        }
    }
    t.ops = ops;
    if t.found.is_empty() {
        return Ok(());
    }
    topo.build(b);
    edits.clear();
    // A moved read's loan moves with it: its `LoanBegin` follows the copy,
    // and the begin's closes name the new one.
    let mut closes: hd_base::HashMap<u32, Vec<u32>> = hd_base::HashMap::default();
    if t.found
        .iter()
        .any(|&(v, _, _)| t.lent.get(v as usize).is_some_and(|&x| x != NONE))
    {
        for x in 0..b.len() {
            if b.tags[x] == Tag::LoanClose {
                closes.entry(b.data[x][0]).or_default().push(u32_of(x));
            }
        }
    }
    let n = u32_of(b.len());
    for &(v, i, at) in &t.found {
        let (x, c) = (v as usize, i as usize);
        if topo.blk[x] == NONE || topo.blk[x] != topo.blk[c] {
            continue;
        }
        let e = edits.insert(
            topo.blk[c],
            topo.pos[c],
            b.tags[x],
            b.data[x],
            b.ty[x],
            b.syn[x],
        );
        edits.rewrite(i, at, e);
        edits.remove(v);
        if let Some(&begin) = t.lent.get(x).filter(|&&x| x != NONE) {
            let word = b.data[begin as usize][1];
            let moved = edits.insert(
                topo.blk[c],
                topo.pos[c],
                Tag::LoanBegin,
                [n + e, word],
                hd_types::Ty::VOID,
                b.syn[begin as usize],
            );
            edits.remove(begin);
            for &close in closes.get(&begin).into_iter().flatten() {
                b.data[close as usize][0] = n + moved;
            }
        }
    }
    splice::apply(b, topo, edits)?;
    edits.clear();
    Ok(())
}

/// The local whose place `Read copy` or `Ref` `v` names, when the place is
/// the local or a field path of it.
fn field_path_local(b: &Body, v: usize) -> Option<u32> {
    match b.tags[v] {
        Tag::Read if b.data[v][1] == ReadMode::Copy as u32 => {}
        Tag::Ref => {}
        _ => return None,
    }
    let view = b.view(b.data[v][0]);
    let l = view.local()?;
    b.extra[view.from as usize..view.to as usize]
        .iter()
        .all(|&w| w & place::PROJ_KIND == place::PROJ_FIELD)
        .then_some(l)
}

/// How many operands name each instruction's value.
fn count_uses(b: &Body, ops: &mut Vec<Operand>, uses: &mut Vec<u32>) {
    uses.clear();
    uses.resize(b.len(), 0);
    for i in 0..b.len() {
        operands(b, i, ops);
        for op in ops.iter() {
            uses[op.value as usize] += 1;
        }
    }
}

/// Whether the instructions strictly between `v` and its consumer `i`
/// read local `l` where `v`'s place overlaps, so `v` is not its last
/// access (a disjoint field's read moves on its own, `super::moves`), and
/// none of them can change `l`: no store or `&mut` rooted at `l` (through
/// a chain of reads too), no closure that captures it other than by copy,
/// no suspension, and no collection change. A shared reference rooted at
/// `l` reads it. When a `&mut` or a shared capture elsewhere in the body
/// may reach `l`, no call or store at all.
fn clear_between(b: &Body, l: u32, v: usize, i: usize, tables: &mut Tables) -> bool {
    if tables.roots.is_empty() {
        tables.roots = b.read_roots();
    }
    let roots = &tables.roots;
    let mut reads = false;
    let mut writes = false;
    for x in v + 1..i {
        match b.tags[x] {
            Tag::Read => reads |= overlaps(b, roots, b.data[v][0], b.data[x][0], l),
            Tag::Ref if b.data[x][1] & ref_word::MUT == 0 => {
                reads |= overlaps(b, roots, b.data[v][0], b.data[x][0], l);
            }
            Tag::Store | Tag::Ref => {
                if b.root_local(roots, b.data[x][0]) == Some(l) {
                    return false;
                }
                writes |= b.tags[x] == Tag::Store;
            }
            Tag::Closure => {
                let rec = b.record(b.data[x][1]);
                for c in rec[0]..rec[0] + rec[1] {
                    if b.cap_local[c as usize].raw() == l {
                        if b.cap_mode.get(c as usize) != Some(&CaptureMode::Copy) {
                            return false;
                        }
                        reads = true;
                    }
                }
            }
            Tag::Intrinsic => match IntrinsicOp::from_u32(b.data[x][0]) {
                Some(
                    IntrinsicOp::StrIndex
                    | IntrinsicOp::StrConcat
                    | IntrinsicOp::StrEq
                    | IntrinsicOp::TagMap,
                ) => {}
                _ => return false,
            },
            Tag::Call | Tag::CallValue => writes = true,
            t if t.is_await() => return false,
            _ => {}
        }
    }
    if !reads {
        return false;
    }
    if writes && tables.reach.is_empty() {
        count_reach(b, &tables.roots, &mut tables.reach);
    }
    !writes || tables.reach[l as usize] == u32::from(mut_ref(b, v))
}

/// Whether place word `w` reads part of the place `p` of local `l` names
/// or contains it: one's field path is a prefix of the other's. A place
/// rooted at `l` through a chain of reads counts as overlapping.
fn overlaps(b: &Body, roots: &[Root], p: u32, w: u32, l: u32) -> bool {
    let (pv, wv) = (b.view(p), b.view(w));
    if wv.local() != Some(l) {
        return b.root_local(roots, w) == Some(l);
    }
    let a = &b.extra[pv.from as usize..pv.to as usize];
    let c = &b.extra[wv.from as usize..wv.to as usize];
    let k = a.len().min(c.len());
    a[..k] == c[..k]
}

/// Whether instruction `x` is a `&mut` reference.
fn mut_ref(b: &Body, x: usize) -> bool {
    b.tags[x] == Tag::Ref && b.data[x][1] & ref_word::MUT != 0
}

/// Counts, per local, the `&mut`s rooted at it and its shared captures:
/// whatever may change it through memory.
fn count_reach(b: &Body, roots: &[Root], reach: &mut Vec<u32>) {
    reach.clear();
    reach.resize(b.local_ty.len(), 0);
    for x in 0..b.len() {
        match b.tags[x] {
            Tag::Ref if mut_ref(b, x) => {
                if let Some(l) = b.root_local(roots, b.data[x][0]) {
                    reach[l as usize] += 1;
                }
            }
            Tag::Closure => {
                let rec = b.record(b.data[x][1]);
                for c in rec[0]..rec[0] + rec[1] {
                    if b.cap_mode.get(c as usize).is_some_and(|m| m.shares()) {
                        reach[b.cap_local[c as usize].raw() as usize] += 1;
                    }
                }
            }
            _ => {}
        }
    }
}

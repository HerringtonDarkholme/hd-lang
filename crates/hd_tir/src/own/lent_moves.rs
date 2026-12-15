//! Borrows at last use (#3095): the checker's `borrow` of a place in a
//! local or an owned value, after which no path touches that place again,
//! becomes a `move` of the place, as Swift consumes a value at its last
//! use. Its value then owns what it read: a match's arms move their
//! payloads out of it, and the place's own drop has nothing left to
//! release. A `borrow` that is not the last use stays, and the passes
//! read its place in place (`lend_places`). Only a non-`Copy` value
//! reaches here: a `borrow` of a `Copy` one is a `copy` by then.
//!
//! A **root** is the place a candidate reads, with no dereference on the
//! way: a field and variant path of a local (`[$l]`, `[$l .item]`,
//! `[$l as .Some .0]`) or of an owned value (`[%v .0]`, `[%v as .Ok .0]`).
//! A local a closure captures, a reference that may outlive the
//! instructions using it addresses, or that is a parameter of a `Default`
//! body (its call lends it) has no roots. An access of an overlapping
//! path of the local after the read keeps the borrow, as does a use of
//! the value, or of a reference into an overlapping path; so does a use,
//! after it, of the value of another candidate whose root overlaps, which
//! reads the place in place while it lives. A use of the read's own value
//! does not: once it moves, that value is what it reads.
//!
//! One backward liveness walk over the structured control flow
//! (`ir::flow`), one bit per root and one per candidate: O(N × B / 64)
//! for N instructions and B bits, plus each access's overlap test against
//! its base's roots and each candidate's test of the candidates whose
//! roots overlap its own, which share its base. A body with a `defer` keeps its borrows: its suite
//! may read the place after the last use the walk sees.

use hd_base::SliceSort as _;

use super::{OwnCx, Tri, operands, owned_value};
use crate::ir::flow::{Backward, BitArena, Flow, backward};
use crate::ir::{
    Body, BodyKind, Loc, NONE, Op, PlaceRoot, Proj, ReadMode, Ref, Tag, local_flags, u32_of,
};

/// A variant step in a path, beside a field's index.
const VARIANT: u32 = 1 << 31;

/// The root of a place word and its field and variant steps up to the
/// first dereference.
fn root_path(b: &Body, word: u32) -> Option<(PlaceRoot, Vec<u32>)> {
    let p = b.decode_place(word)?;
    let path = p
        .proj
        .iter()
        .map_while(|s| match *s {
            Proj::Field(k) => Some(k),
            Proj::Variant(k) => Some(k | VARIANT),
            Proj::Deref => None,
        })
        .collect();
    Some((p.root, path))
}

fn overlaps(a: &[u32], c: &[u32]) -> bool {
    a.starts_with(c) || c.starts_with(a)
}

/// The walk's tables. A **base** is a local or a value whose paths are
/// roots: a local's base is its index, a value's one past the locals.
struct Tables {
    record: bool,
    /// Per instruction: its candidate bit, or `NONE`.
    cand: Vec<u32>,
    /// Per bit, for a candidate: its root's bit, and the candidates whose
    /// roots overlap its root, itself included.
    root: Vec<u32>,
    near: Vec<Vec<u32>>,
    /// Per instruction: the base of the value it makes, or `NONE`.
    vbase: Vec<u32>,
    /// Per instruction: the candidate whose place a chain of borrows reads
    /// in place, or `NONE`.
    lends: Vec<u32>,
    /// Per instruction: the `Ref` a reference that dies within its uses'
    /// instructions is, itself or coerced, or `NONE`.
    refs: Vec<u32>,
    /// Per base: its roots' paths and bits.
    parts: Vec<Vec<(Vec<u32>, u32)>>,
    /// Per instruction: its place's access in `accesses`, or `NONE` when
    /// its place's base has no roots.
    access: Vec<u32>,
    /// Each access: its base, path, and whether it reaches no memory.
    accesses: Vec<(u32, Vec<u32>, bool)>,
    /// The base of the place root the instruction the walk is in uses,
    /// whose use is the place's path, not all of the value.
    skip: u32,
    moves: Vec<u32>,
}

impl Tables {
    /// The base of a place root, if it has roots.
    fn base(&self, root: PlaceRoot) -> u32 {
        let base = match root {
            PlaceRoot::Local(l) => l.raw(),
            PlaceRoot::Value(r) => match r.as_inst() {
                Some(v) => self.vbase[v.0 as usize],
                None => NONE,
            },
            _ => NONE,
        };
        if base != NONE && !self.parts[base as usize].is_empty() {
            base
        } else {
            NONE
        }
    }

    /// An access of `path` of `base`: each overlapping root is live before
    /// it, but one a store into all of `path` makes anew.
    fn touch(&self, s: &mut BitArena, live: usize, base: u32, path: &[u32], store: bool) {
        for (p, bit) in &self.parts[base as usize] {
            if overlaps(p, path) {
                s.set(live, *bit, !(store && p.starts_with(path)));
            }
        }
    }

    /// The base, path and directness of the place instruction `x`
    /// accesses, if its base has roots.
    fn place(&self, x: usize) -> Option<&(u32, Vec<u32>, bool)> {
        self.accesses.get(self.access[x] as usize)
    }

    /// Each place instruction's access ([`Tables::place`]), once the roots
    /// are known.
    fn index_accesses(&mut self, b: &Body) {
        for x in 0..b.len() {
            if b.tags[x].operands().0 != Op::Place {
                continue;
            }
            let Some((root, path)) = root_path(b, b.data[x][0]) else {
                continue;
            };
            let base = self.base(root);
            if base != NONE {
                self.access[x] = u32_of(self.accesses.len());
                let direct = b.view(b.data[x][0]).derefs(b) == 0;
                self.accesses.push((base, path, direct));
            }
        }
    }
}

impl Backward for Tables {
    fn recording(&mut self, record: bool) {
        self.record = record;
    }

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, live: usize) {
        let i = x as usize;
        let c = self.cand[i];
        if c != NONE {
            let dead = !s.get(live, self.root[c as usize])
                && self.near[c as usize]
                    .iter()
                    .all(|&o| o == c || !s.get(live, o));
            if self.record && dead {
                self.moves.push(x);
            }
            // Its value is made here: dead before.
            s.set(live, c, false);
        }
        // A value with roots is made here: none of them is live before.
        let v = self.vbase[i];
        if v != NONE {
            for &(_, bit) in &self.parts[v as usize] {
                s.set(live, bit, false);
            }
        }
        // A store into all of a local's path makes the path anew.
        if b.tags[i] == Tag::Store
            && let Some((base, path, direct)) = self.place(i)
            && (*base as usize) < b.local_ty.len()
        {
            self.touch(s, live, *base, path, *direct);
        }
    }

    fn ran(&mut self, b: &Body, x: u32, _: &mut BitArena, _: usize) {
        self.skip = match self.place(x as usize) {
            Some(&(base, _, _)) if base as usize >= b.local_ty.len() => base,
            _ => NONE,
        };
    }

    fn uses(&mut self, _: &Body, v: u32, s: &mut BitArena, live: usize) {
        let v = v as usize;
        // A use of a value read in place of a candidate's place.
        if self.lends[v] != NONE {
            s.set(live, self.lends[v], true);
        }
        // A value with roots: its place's root uses the place's path, read
        // when the instruction is, any other use all of it.
        let base = self.vbase[v];
        if base != NONE && !self.parts[base as usize].is_empty() {
            if base == self.skip {
                self.skip = NONE;
            } else {
                self.touch(s, live, base, &[], false);
            }
        }
        // A use of a reference into a local's path.
        let r = self.refs[v];
        if r != NONE
            && let Some((base, path, _)) = self.place(r as usize)
        {
            self.touch(s, live, *base, path, false);
        }
    }

    fn reads(&mut self, b: &Body, x: u32, s: &mut BitArena, live: usize) {
        self.skip = NONE;
        let i = x as usize;
        // A local's store is a write (`stmt`); any other access reads.
        if let Some((base, path, _)) = self.place(i)
            && !(b.tags[i] == Tag::Store && (*base as usize) < b.local_ty.len())
        {
            self.touch(s, live, *base, path, false);
        }
    }
}

/// Turns each `borrow` at its root's last use into a `move` ([the
/// module](self)).
pub(crate) fn run(b: &mut Body, cx: &dyn OwnCx, flow: &mut Flow) {
    let n = b.len();
    if b.tags.contains(&Tag::Defer) || !(0..n).any(|i| b.is_borrow(u32_of(i))) {
        return;
    }
    // The locals with no roots: captured, lent by the call, or addressed
    // by a reference that may outlive the instructions that use it.
    let locals = b.local_ty.len();
    let mut barred = vec![false; locals];
    for c in &b.cap_local {
        barred[c.idx()] = true;
    }
    if b.kind == BodyKind::Default {
        for (l, &f) in b.local_flags.iter().enumerate() {
            if f & local_flags::PARAM != 0 {
                barred[l] = true;
            }
        }
    }
    let refs = contained_refs(b, cx, &mut barred);
    let mut t = Tables {
        record: false,
        cand: vec![NONE; n],
        root: Vec::new(),
        near: Vec::new(),
        vbase: vec![NONE; n],
        lends: vec![NONE; n],
        refs,
        parts: vec![Vec::new(); locals],
        access: vec![NONE; n],
        accesses: Vec::new(),
        skip: NONE,
        moves: Vec::new(),
    };
    let alloc = |t: &mut Tables| {
        t.root.push(NONE);
        t.near.push(Vec::new());
        u32_of(t.root.len() - 1)
    };
    // Each candidate's base, root path and bits.
    let mut found: Vec<(u32, Vec<u32>, u32, u32)> = Vec::new();
    // In instruction order: a place's root comes before it.
    for i in 0..n {
        if !b.is_borrow(u32_of(i)) {
            continue;
        }
        let Some((root, path)) = root_path(b, b.data[i][0]) else {
            continue;
        };
        let deref = b
            .decode_place(b.data[i][0])
            .is_some_and(|p| p.proj.contains(&Proj::Deref));
        let at = |r: crate::ir::Ref| r.as_inst().map(|u| u.0 as usize);
        let base = match root {
            // A borrow rooted at a borrow, through a reference or not,
            // reads in place what that borrow reads.
            PlaceRoot::Value(r) if at(r).is_some_and(|u| b.is_borrow(u32_of(u))) => {
                let u = at(r).unwrap_or_default();
                t.lends[i] = if deref {
                    b.loan_read(u32_of(u))
                        .map_or(NONE, |read| t.lends[read as usize])
                } else {
                    t.lends[u]
                };
                continue;
            }
            _ if deref => continue,
            PlaceRoot::Local(l) if !barred[l.idx()] => l.raw(),
            PlaceRoot::Value(r) => match at(r) {
                Some(u) if owned_value(b, u) => {
                    if t.vbase[u] == NONE {
                        t.vbase[u] = u32_of(t.parts.len());
                        t.parts.push(Vec::new());
                    }
                    t.vbase[u]
                }
                _ => continue,
            },
            _ => continue,
        };
        let known = t.parts[base as usize].iter().find(|(q, _)| *q == path);
        let bit = if let Some(&(_, bit)) = known {
            bit
        } else {
            let bit = alloc(&mut t);
            t.parts[base as usize].push((path.clone(), bit));
            bit
        };
        let c = alloc(&mut t);
        t.cand[i] = c;
        t.lends[i] = c;
        t.root[c as usize] = bit;
        found.push((base, path, bit, c));
    }
    if found.is_empty() {
        return;
    }
    // The candidates whose roots overlap, compared within each base only.
    found.sort_stable_by_key(|f| f.0);
    for group in found.chunk_by(|x, y| x.0 == y.0) {
        for (_, p, _, c) in group {
            for (_, q, _, d) in group {
                if overlaps(p, q) {
                    t.near[*c as usize].push(*d);
                }
            }
        }
    }
    t.index_accesses(b);
    flow.arena.words = t.root.len().div_ceil(64);
    backward(b, flow, &mut t);
    for x in t.moves {
        b.data[x as usize][1] = ReadMode::Move as u32;
    }
}

/// Per instruction, the `Ref` of a local's own storage that it is or
/// that it reads through, when no reference into the local outlives the
/// instructions that use it. An alias of the reference is a coercion of
/// it, a read of it, or a `borrow` through it; any other use of one must
/// end its loan, inspect it (a scrutinee), read through it, or be an
/// argument of a call whose plain result holds no reference. Every other
/// addressed local is barred. O(instructions + operands); the alias pass
/// repeats only while an alias's user stands before its definition.
fn contained_refs(b: &Body, cx: &dyn OwnCx, barred: &mut [bool]) -> Vec<u32> {
    let n = b.len();
    let mut refs = vec![NONE; n];
    for (i, r) in refs.iter_mut().enumerate() {
        if b.tags[i] == Tag::Ref && b.local_in_place(b.data[i][0]).is_some() {
            *r = u32_of(i);
        }
    }
    if !refs.iter().any(|&r| r != NONE) {
        return refs;
    }
    // The aliases: a coercion of a reference, a read of all of it, or a
    // borrow through it. Values come before their users but for a block's
    // tail, so a pass repeats only when an alias's user came first.
    let mut again = true;
    while again {
        // A user before its operand, and a new alias, call for one more pass.
        let (mut ahead, mut found) = (false, false);
        for u in 0..n {
            let v = match b.tags[u] {
                _ if refs[u] != NONE => continue,
                Tag::Coerce => Ref(b.data[u][0]).as_inst().map(|v| v.0),
                Tag::Read => match b.view(b.data[u][0]) {
                    view if b.data[u][1] == ReadMode::Borrow as u32
                        || view.steps(b).next().is_none() =>
                    {
                        match view.root {
                            crate::ir::Root::Value(v) => Some(v),
                            _ => None,
                        }
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(v) = v {
                if refs[v as usize] == NONE {
                    ahead |= v as usize > u;
                } else {
                    refs[u] = refs[v as usize];
                    found = true;
                }
            }
        }
        again = ahead && found;
    }
    let plain = |ty| cx.copies(ty) == Tri::Yes && !cx.tracked(ty);
    let mut ops = Vec::new();
    for u in 0..n {
        operands(b, u, &mut ops);
        for op in &ops {
            let r = refs[op.value as usize];
            if r == NONE || refs[u] == r {
                continue;
            }
            let through = b.tags[u].operands().0 == Op::Place && op.at == Loc::Data(0);
            let contained = match b.tags[u] {
                Tag::LoanEnd | Tag::Match | Tag::SwitchTag => true,
                Tag::Call | Tag::CallValue => plain(b.ty[u]),
                // A read through it copies or moves out a part.
                Tag::Read => through,
                _ => false,
            };
            if !contained && let Some(l) = b.local_in_place(b.data[r as usize][0]) {
                barred[l.idx()] = true;
            }
        }
    }
    for r in &mut refs {
        if *r != NONE
            && b.local_in_place(b.data[*r as usize][0])
                .is_some_and(|l| barred[l.idx()])
        {
            *r = NONE;
        }
    }
    refs
}

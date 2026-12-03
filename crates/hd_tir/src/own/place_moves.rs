//! Moves out of a place (`docs/compiler/ownership.md`, "Moves Out Of A
//! Place"): a `copy` read of a place behind a `&mut T` parameter that
//! every path overwrites whole before anything can see it again moves. It
//! takes the place's count with no `Retain`, and the overwriting `Store`
//! finds the place empty, so it releases nothing ([`super::overwrites`]).
//! It is the place form of [`super::moves`]' last use, decided before the
//! borrow derivation, which reads a `move` as a write of its place.
//!
//! A place is the parameter's referent with fields, variant payloads and
//! list elements under it (`[*$xs [%i] .name]`); an element index is keyed
//! by the local it reads, so `xs[i]` read twice is one place. Between the
//! move and the overwrite the place is moved out, and anything that could
//! see it ends the move, which then stays a copy: a read, `Ref`, check,
//! drop or partial store of an overlapping place (indices may be equal), a
//! store into an index's local, a call or intrinsic given a reference into
//! an overlapping place, a suspension (its cancellation leaves), a
//! `Return`, and the body's end: the caller reads the place. Nothing else
//! reaches the referent: a `&mut` is the only use of its place while it
//! lives (`ref.excl.mut`); any other way to an object it lies in, a `*T`,
//! a shared variable or a top-level binding, meets a run-time loan whose
//! conflicting read panics (`ref.excl.alias.conflict`); and std's raw
//! pointers, as Rust's, never alias a live `&mut`. A callee given the whole
//! reference touches the fields its release summary names
//! ([`OwnCx::param_fields`], [`Tables::param_fields`]: what the census
//! below finds in its own body). One backward liveness walk decides, one
//! bit per place.
//!
//! Why the cleanup needs no flag. A panic runs no cleanup
//! (`flow.cleanup.panic`), and every other way out is a `Return` or the
//! end, which end a move: so no drop or caller ever finds a moved place,
//! and it needs no zeroing (known-null's rule 4), as rustc's drop
//! elaboration needs no flag for a place statically uninitialized at an
//! assignment. Rust refuses a move out of `*r` (E0507) because a panic
//! unwinds and would drop it, so it takes `mem::take`, which leaves a
//! value; nothing unwinds here. Swift's `modify` accessor lends the storage
//! for the same window. A forward walk then checks each overwrite: a
//! `Store` that one path reaches moved and another not would need a flag,
//! so every move of that place stays a copy instead.
//!
//! A local that holds the moved value for the whole window, stored only
//! in parts, becomes the place itself ([`in_place`]): `let mut c = xs[i];
//! c.a += 1; xs[i] = c` reads and writes `xs[i].a`, with no copy of the
//! other fields, as `xs[i].a += 1` does. The rule tracks the place, not
//! the count: a read of a struct with no counted field moves nothing, so
//! it is a candidate only when it binds a local, and its place moves only
//! into a holder that becomes the place ([`uncounted`]). Rust's MIR keeps
//! that copy and LLVM drops it after SROA, as stores of values just loaded
//! from the same `noalias` address; Swift's SIL keeps it, since its
//! uniqueness check sits between the read and the store. Here the check
//! moves before the read, which leaves nothing in between.
//!
//! A move out of an element makes each list on its path unique first (an
//! `IsUnique` before the read), so no second owner sees the moved value
//! through a shared buffer; nothing can share the list again before the
//! store, so the checks inside the window go. Map values change through
//! `MapSet`, which releases the old value itself: no `Store` refills them,
//! and they keep their copies.
//!
//! Cost: one census of place words and operands, O(N + P) hashed place
//! prefixes for N instructions and P place words; then one backward and
//! one forward walk, O(N × W) for W words of place bits.

use hd_base::{HashMap, SliceSort as _};

use super::flow::{Backward, BitArena, Flow, Forward, Suites, backward_blocks, forward};
use super::{Operand, OwnCx, Role, operands, splice};
use crate::ir::{
    Body, DEREF, Loc, NONE, Nest, Proj, ReadMode, Ref, Root, Tag, Topology, is_suspension, place,
    u32_of,
};
use hd_types::Ty;

/// An element index read from a local, in a key: the local, not the read.
const INDEX_LOCAL: u32 = 1 << 31;
/// Any index, in a key compared for overlap.
const ANY: u32 = NONE;

/// What a value reaches: (root, the place's steps, whether the value is
/// that place's address rather than what it holds).
type Reach = Option<(u32, Vec<u32>, bool)>;

#[derive(Default)]
pub(crate) struct Tables {
    /// Per local: its root number if it is a `&T` or `&mut T` parameter, else
    /// `NONE`; whether a `Ref` addresses it (an index it keys could
    /// change unseen).
    root: Vec<u32>,
    addressed: Vec<bool>,
    /// Per root: taken out (stored, captured, or lent where its uses are
    /// not followed), whether a `&mut`, and its parameter's position.
    out: Vec<bool>,
    mutable: Vec<bool>,
    position: Vec<u32>,
    /// Per root: the referent's fields the body and its callees may touch,
    /// sorted, or `None` for any part ([`Tables::touched`]).
    fields: Vec<Option<Vec<u32>>>,
    callee_fields: Vec<u32>,
    /// Each candidate place's bit by (root, steps); for overlap, the bits
    /// under each place and at each place, indices as [`ANY`].
    keys: HashMap<(u32, Vec<u32>), u32>,
    under: HashMap<(u32, Vec<u32>), Vec<u32>>,
    at: HashMap<(u32, Vec<u32>), Vec<u32>>,
    bit_root: Vec<u32>,
    /// (local, bit): a store into the local changes the bit's index.
    index_of: Vec<(u32, u32)>,
    /// Per instruction: whether it ends every move, and the exact bit of
    /// a candidate read or a store; sorted (instruction, bit) of what it
    /// touches, and of the lists it checks that a bit's element lies in.
    all: Vec<bool>,
    exact: Vec<u32>,
    touch: Vec<(u32, u32)>,
    checks: Vec<(u32, u32)>,
    record: bool,
    /// Per instruction: whether the walk proved the read last.
    last: Vec<bool>,
    /// Per bit: a store reached it both moved and not. Per instruction:
    /// a store reached moved (1), unmoved (2); a check's bit moved.
    mixed: Vec<bool>,
    reached: Vec<u8>,
    unique_by: Vec<u32>,
    /// Per local: the bit of the move its one whole store takes, which
    /// makes it the place's holder, or `NONE`; that store; and whether
    /// something uses it outside the move's window.
    holder: Vec<u32>,
    init: Vec<u32>,
    outside: Vec<bool>,
    flow: Flow,
    scratch: Vec<u32>,
    ops: Vec<Operand>,
    /// The stores that find their place moved out, for known-null's
    /// empty-store observations.
    pub(crate) empty_stores: Vec<u32>,
}

impl Tables {
    /// The root and steps of place `word`, through values that address or
    /// hold a place under a root (`[%r .f]` of `%r = Ref [*$0 .g]` is
    /// `[*$0 .g .f]`).
    fn resolve(&self, b: &Body, word: u32, reach: &[Reach]) -> Option<(u32, Vec<u32>)> {
        let p = b.view(word);
        let (root, mut steps, mut from) = match p.root {
            Root::Local(l) => (self.root[l as usize], Vec::new(), p.from),
            Root::Value(v) => {
                let (r, base, address) = reach[v as usize].clone()?;
                // An address's first dereference reaches the place itself.
                if address
                    && b.extra.get(p.from as usize).map(|w| w & place::PROJ_KIND)
                        != Some(place::PROJ_DEREF)
                {
                    return None;
                }
                (r, base, p.from + u32::from(address))
            }
            _ => return None,
        };
        if root == NONE {
            return None;
        }
        while from < p.to {
            let w = b.extra[from as usize];
            match w & place::PROJ_KIND {
                place::PROJ_ELEM => {
                    let ix = b.extra[from as usize + 1];
                    let read = Ref(ix)
                        .as_inst()
                        .map(|r| r.0 as usize)
                        .filter(|&i| b.tags[i] == Tag::Read);
                    let local = read
                        .map(|i| b.view(b.data[i][0]))
                        .filter(|q| q.whole())
                        .and_then(crate::ir::PlaceView::local)
                        .filter(|&l| !self.addressed[l as usize]);
                    steps.extend([place::PROJ_ELEM, local.map_or(ix, |l| l | INDEX_LOCAL)]);
                    from += 2;
                }
                place::PROJ_DEREF => {
                    steps.push(DEREF);
                    from += 1;
                }
                _ => {
                    steps.push(w);
                    from += 1;
                }
            }
        }
        Some((root, steps))
    }

    /// Calls `f` with each bit whose place overlaps steps `s` of root `r`:
    /// under or at it (unless `!below`: at it), and above it.
    fn overlapping(&self, r: u32, s: &[u32], below: bool, f: &mut impl FnMut(u32)) {
        if self.keys.is_empty() {
            return;
        }
        let mut wild = wild(s);
        let at = if below { &self.under } else { &self.at };
        at.get(&(r, wild.clone()))
            .into_iter()
            .flatten()
            .copied()
            .for_each(&mut *f);
        while !wild.is_empty() {
            wild.truncate(wild.len() - step_len(&wild));
            self.at
                .get(&(r, wild.clone()))
                .into_iter()
                .flatten()
                .copied()
                .for_each(&mut *f);
        }
    }
}

impl Tables {
    /// Each reference parameter's position and touched fields.
    pub(crate) fn param_fields(&self) -> super::ParamFields {
        self.position
            .iter()
            .copied()
            .zip(self.fields.iter().cloned())
            .collect()
    }

    /// Notes that the body touches the part at `steps` below root `r`'s
    /// referent: its first field, or all of it.
    fn touched(&mut self, r: u32, steps: &[u32]) {
        let Some(fields) = &mut self.fields[r as usize] else {
            return;
        };
        match steps.first() {
            Some(&f) if f & place::PROJ_KIND == place::PROJ_FIELD && f != DEREF => {
                if let Err(at) = fields.binary_search(&f) {
                    fields.insert(at, f);
                }
            }
            _ => self.fields[r as usize] = None,
        }
    }
}

/// Steps with every index as [`ANY`].
fn wild(s: &[u32]) -> Vec<u32> {
    let mut out = s.to_vec();
    for k in 1..out.len() {
        if out[k - 1] == place::PROJ_ELEM {
            out[k] = ANY;
        }
    }
    out
}

/// The length of the last step of `s`: two words for an element.
fn step_len(s: &[u32]) -> usize {
    if s.len() >= 2 && s[s.len() - 2] == place::PROJ_ELEM {
        2
    } else {
        1
    }
}

/// Decides the moves out of places in `b` and writes them, with an
/// `IsUnique` before each element move in `edits`. Whether it edited.
pub(crate) fn run(
    b: &mut Body,
    topo: &Topology,
    cx: &dyn OwnCx,
    t: &mut Tables,
    edits: &mut splice::Tables,
) -> bool {
    t.empty_stores.clear();
    let Some(&root) = b.sub_root.first() else {
        return false;
    };
    if !census(b, topo, cx, t) {
        return false;
    }
    let mut flow = std::mem::take(&mut t.flow);
    flow.arena.words = t.bit_root.len().div_ceil(64);
    t.last.clear();
    t.last.resize(b.len(), false);
    backward_blocks(b, topo, &mut flow, t, &[root]);
    let moved: Vec<u32> = (0..u32_of(b.len()))
        .filter(|&i| t.last[i as usize])
        .collect();
    if moved.is_empty() {
        t.flow = flow;
        return false;
    }
    let k = t.bit_root.len();
    t.mixed.clear();
    t.mixed.resize(k, false);
    t.reached.clear();
    t.reached.resize(b.len(), 0);
    t.unique_by.clear();
    t.unique_by.resize(b.len(), NONE);
    holders(b, t, &moved);
    flow.arena.free(0);
    flow.arena.words = (2 * k).div_ceil(64);
    let st = flow.arena.alloc(None);
    for bit in 0..u32_of(k) {
        flow.arena.set(st, u32_of(k) + bit, true);
    }
    forward(
        b,
        topo,
        &mut flow,
        &mut Check {
            t: &mut *t,
            moved: &moved,
        },
        root,
        st,
    );
    t.flow = flow;
    uncounted(b, cx, t, &moved);
    refills(b, topo, t, &moved);
    let gone = in_place(b, t, edits);
    let mut edited = gone.iter().any(|&g| g);
    for &i in &moved {
        let i = i as usize;
        if t.mixed[t.exact[i] as usize] {
            continue;
        }
        if !gone[i] {
            b.data[i][1] = ReadMode::Move as u32;
        }
        let word = b.data[i][0];
        let p = b.view(word);
        let mut x = p.from;
        while x < p.to {
            if b.extra[x as usize] & place::PROJ_KIND == place::PROJ_ELEM {
                let list = super::insert::prefix(b, word, x);
                edits.insert(
                    topo.blk[i],
                    topo.pos[i],
                    Tag::IsUnique,
                    [list, 0],
                    Ty::VOID,
                    b.syn[i],
                );
                edited = true;
                x += 1;
            }
            x += 1;
        }
    }
    for (i, gone) in gone.into_iter().enumerate() {
        let bit = t.exact[i];
        let live = |bit: u32| bit != NONE && !t.mixed[bit as usize];
        if live(t.unique_by[i]) {
            edits.remove(u32_of(i));
            edited = true;
        }
        if b.tags[i] == Tag::Store && t.reached[i] == 1 && live(bit) && !gone {
            t.empty_stores.push(u32_of(i));
        }
    }
    edited
}

/// The holders: a local whose one whole store is of a move's value, the
/// value's one use, that no `Ref`, capture or check reaches and that only
/// part stores change otherwise (`let mut c = xs[i]; c.a += 1; xs[i] =
/// c`). A local changed as a collection (`block.push(b)`) keeps its
/// header in a Wasm local instead, which a loop of changes reads for
/// nothing.
fn holders(b: &Body, t: &mut Tables, moved: &[u32]) {
    let locals = b.local_ty.len();
    for v in [&mut t.holder, &mut t.init] {
        v.clear();
        v.resize(locals, NONE);
    }
    t.outside.clear();
    t.outside.resize(locals, false);
    let mut uses = vec![(0u32, NONE); b.len()];
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..b.len() {
        operands(b, i, &mut ops);
        for op in &ops {
            let u = &mut uses[op.value as usize];
            *u = (u.0 + 1, u32_of(i));
        }
        let changed = match b.tags[i] {
            Tag::Ref | Tag::IsUnique => b.view(b.data[i][0]).local(),
            _ => None,
        };
        if let Some(l) = changed {
            t.outside[l as usize] = true;
        }
    }
    t.ops = ops;
    for c in &b.cap_local {
        t.outside[c.idx()] = true;
    }
    for &r in moved {
        let (count, taker) = uses[r as usize];
        let Some((l, true)) = (count == 1)
            .then(|| b.stored_local(taker as usize))
            .flatten()
        else {
            continue;
        };
        let l = l.idx();
        let fresh = t.holder[l] == NONE && t.root[l] == NONE;
        t.outside[l] |= !fresh || b.local_flags[l] & crate::ir::local_flags::PARAM != 0;
        t.holder[l] = t.exact[r as usize];
        t.init[l] = taker;
    }
    for i in 0..b.len() {
        if let Some((l, whole)) = b.stored_local(i)
            && t.holder[l.idx()] != NONE
            && whole
            && t.init[l.idx()] != u32_of(i)
        {
            t.outside[l.idx()] = true;
        }
    }
}

/// A read with no count moves nothing, so its place moves only into a
/// holder that becomes the place ([`in_place`]); any other move of it
/// stays a copy, with no check moved, as if the walk had not seen it.
fn uncounted(b: &Body, cx: &dyn OwnCx, t: &mut Tables, moved: &[u32]) {
    let mut held = vec![false; b.len()];
    for (l, &init) in t.init.iter().enumerate() {
        if init != NONE
            && !t.outside[l]
            && let Some(r) = Ref(b.data[init as usize][1]).as_inst()
        {
            held[r.0 as usize] = true;
        }
    }
    for &r in moved {
        if !held[r as usize] && !cx.counted(b.ty[r as usize]) {
            t.mixed[t.exact[r as usize] as usize] = true;
        }
    }
}

/// Each holder whose every use lies in its move's window becomes the place
/// itself, as Swift's `modify` lends its storage: its reads and part
/// stores are the place's, and the move, the holder's store, its drops and
/// the stores of it back go. Per instruction: whether it went.
fn in_place(b: &mut Body, t: &Tables, edits: &mut splice::Tables) -> Vec<bool> {
    let mut gone = vec![false; b.len()];
    let mut place = vec![NONE; b.local_ty.len()];
    for (l, at) in place.iter_mut().enumerate() {
        let bit = t.holder[l];
        if bit == NONE || t.outside[l] || t.mixed[bit as usize] {
            continue;
        }
        let init = t.init[l] as usize;
        let Some(read) = Ref(b.data[init][1]).as_inst().map(|r| r.0 as usize) else {
            continue;
        };
        *at = b.data[read][0];
        gone[init] = true;
        gone[read] = true;
    }
    if !place.iter().any(|&p| p != NONE) {
        return gone;
    }
    let held = |b: &Body, w: u32| b.view(w).local().filter(|&l| place[l as usize] != NONE);
    // A store of the holder back into its place.
    for i in 0..b.len() {
        if b.tags[i] == Tag::Store
            && let Some(v) = Ref(b.data[i][1]).as_inst().map(|v| v.0 as usize)
            && b.tags[v] == Tag::Read
            && b.view(b.data[v][0]).whole()
            && held(b, b.data[v][0]).is_some_and(|l| t.exact[i] == t.holder[l as usize])
        {
            gone[i] = true;
            gone[v] = true;
        }
    }
    for (i, out) in gone.iter_mut().enumerate() {
        let tag = b.tags[i];
        if !matches!(tag, Tag::Read | Tag::Store | Tag::Drop) || *out {
            continue;
        }
        let Some(l) = held(b, b.data[i][0]) else {
            continue;
        };
        if tag == Tag::Drop {
            *out = true;
            continue;
        }
        // The holder's place word, then its own steps.
        let (p, v) = (place[l as usize], b.view(b.data[i][0]));
        if v.from < v.to {
            let len = b.extra[p as usize];
            let at = u32_of(b.extra.len());
            b.extra.push(len + v.to - v.from);
            b.extra
                .extend_from_within(p as usize + 1..(p + 1 + len) as usize);
            b.extra.extend_from_within(v.from as usize..v.to as usize);
            b.data[i][0] = at;
        } else {
            b.data[i][0] = p;
        }
    }
    for (i, &g) in gone.iter().enumerate() {
        if g {
            edits.remove(u32_of(i));
        }
    }
    b.exit_drops.retain(|&(_, l)| place[l.idx()] == NONE);
    gone
}

/// A store refills its mover's place only with the mover's own index
/// values: the one move that dominates it gives it its place word, or, if
/// none does, the place's moves stay copies.
fn refills(b: &mut Body, topo: &Topology, t: &mut Tables, moved: &[u32]) {
    let mut movers: Vec<(u32, u32)> = moved.iter().map(|&r| (t.exact[r as usize], r)).collect();
    movers.sort_stable();
    // Per bit: the one place word all its moves read, or `NONE`.
    let mut word = vec![NONE; t.bit_root.len()];
    for &(bit, r) in &movers {
        let w = &mut word[bit as usize];
        let at = b.data[r as usize][0];
        *w = if *w == NONE || *w == at { at } else { NONE - 1 };
    }
    let mut nest = None;
    let mut refill = Vec::new();
    for i in 0..b.len() {
        let bit = t.exact[i];
        if b.tags[i] != Tag::Store || bit == NONE || t.reached[i] != 1 {
            continue;
        }
        if word[bit as usize] == b.data[i][0] {
            continue;
        }
        let lo = movers.partition_point(|&(k, _)| k < bit);
        let rows = movers[lo..]
            .iter()
            .take_while(|&&(k, _)| k == bit)
            .map(|&(_, r)| r);
        let nest = nest.get_or_insert_with(|| Nest::new(b, topo));
        match rows
            .into_iter()
            .find(|&r| nest.dominates(topo, r, u32_of(i)))
        {
            Some(r) => refill.push((i, b.data[r as usize][0])),
            None => t.mixed[bit as usize] = true,
        }
    }
    for (i, word) in refill {
        if !t.mixed[t.exact[i] as usize] {
            b.data[i][0] = word;
        }
    }
}

/// Numbers the candidate places and indexes what touches them. False when
/// there is none.
fn census(b: &Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables) -> bool {
    let (n, locals) = (b.len(), b.local_ty.len());
    let params = super::params(b);
    t.root.clear();
    t.root.resize(locals, NONE);
    t.addressed.clear();
    t.addressed.resize(locals, false);
    t.out.clear();
    t.mutable.clear();
    t.position.clear();
    t.fields.clear();
    for (k, &l) in params.iter().enumerate() {
        if cx.local_ref_param(b.item, k, params.len()) {
            t.root[l as usize] = u32_of(t.out.len());
            t.out.push(false);
            t.mutable.push(cx.mutable_ref(b.local_ty[l as usize]));
            t.position.push(u32_of(k));
            t.fields.push(Some(Vec::new()));
        }
    }
    if t.out.is_empty() {
        return false;
    }
    for i in 0..n {
        if b.tags[i] == Tag::Ref
            && let p = b.view(b.data[i][0])
            && let Root::Local(l) = p.root
        {
            t.addressed[l as usize] = true;
            // A reference to the parameter itself could repoint it.
            if t.root[l as usize] != NONE && p.whole() {
                t.out[t.root[l as usize] as usize] = true;
            }
        }
        if let Some((l, _)) = b.stored_local(i)
            && t.root[l.idx()] != NONE
        {
            t.out[t.root[l.idx()] as usize] = true;
        }
    }
    for c in &b.cap_local {
        if t.root[c.idx()] != NONE {
            t.out[t.root[c.idx()] as usize] = true;
        }
    }
    // What each value reaches: a `Ref` its place's address, a borrow its
    // place's value, a read of a root the referent's, a coercion what its
    // operand does.
    let mut reach: Vec<Reach> = vec![None; n];
    for i in 0..n {
        let [a, w] = b.data[i];
        reach[i] = match b.tags[i] {
            Tag::Ref => t.resolve(b, a, &reach).map(|(r, s)| (r, s, true)),
            Tag::Read => match b.view(a).local().filter(|_| b.view(a).whole()) {
                Some(l) if t.root[l as usize] != NONE => {
                    Some((t.root[l as usize], Vec::new(), false))
                }
                _ if w == ReadMode::Borrow as u32 => {
                    t.resolve(b, a, &reach).map(|(r, s)| (r, s, false))
                }
                _ => None,
            },
            Tag::Coerce => Ref(a).as_inst().and_then(|r| reach[r.0 as usize].clone()),
            _ => None,
        };
    }
    candidates(b, topo, cx, t, &reach);
    touches(b, cx, t, &reach);
    for (r, f) in t.fields.iter_mut().enumerate() {
        if t.out[r] {
            *f = None;
        }
    }
    for i in 0..n {
        if t.exact[i] != NONE && t.out[t.bit_root[t.exact[i] as usize] as usize] {
            t.exact[i] = NONE;
        }
    }
    (0..n).any(|i| b.tags[i] == Tag::Read && t.exact[i] != NONE)
}

/// Numbers the counted `copy` reads of a place under one dereference of a
/// root, by fields, variants and list elements.
fn candidates(b: &Body, topo: &Topology, cx: &dyn OwnCx, t: &mut Tables, reach: &[Reach]) {
    t.keys.clear();
    t.under.clear();
    t.at.clear();
    t.bit_root.clear();
    t.index_of.clear();
    t.exact.clear();
    t.exact.resize(b.len(), NONE);
    // A suspension's cancellation leaves with the place moved out.
    let suspends = b.tags.iter().any(|&tag| is_suspension(tag));
    // A read with no count is a candidate only to become the place of the
    // local it binds ([`uncounted`]).
    let mut binds = vec![false; b.len()];
    for i in 0..b.len() {
        if let Some((_, true)) = b.stored_local(i)
            && let Some(v) = Ref(b.data[i][1]).as_inst()
        {
            binds[v.0 as usize] = true;
        }
    }
    for (i, kept) in kept_values(b, cx, t).into_iter().enumerate() {
        if suspends
            || !kept
            || b.tags[i] != Tag::Read
            || b.data[i][1] != ReadMode::Copy as u32
            || topo.sub[i] != 0
            || !binds[i] && !cx.counted(b.ty[i])
        {
            continue;
        }
        let Some((r, s)) = t.resolve(b, b.data[i][0], reach) else {
            continue;
        };
        if !t.mutable[r as usize] {
            continue;
        }
        let map_value = b
            .view(b.data[i][0])
            .steps(b)
            .any(|p| matches!(p, Proj::Elem(ix) if super::insert::entry(b, ix.0).is_some()));
        if s.first() != Some(&DEREF) || s[1..].contains(&DEREF) || map_value {
            continue;
        }
        let next = u32_of(t.bit_root.len());
        let bit = *t.keys.entry((r, s.clone())).or_insert(next);
        if bit == next {
            t.bit_root.push(r);
            let mut cut = wild(&s);
            t.at.entry((r, cut.clone())).or_default().push(bit);
            loop {
                t.under.entry((r, cut.clone())).or_default().push(bit);
                if cut.is_empty() {
                    break;
                }
                cut.truncate(cut.len() - step_len(&cut));
            }
            for k in 1..s.len() {
                if s[k - 1] == place::PROJ_ELEM && s[k] & INDEX_LOCAL != 0 && s[k] != ANY {
                    t.index_of.push((s[k] & !INDEX_LOCAL, bit));
                }
            }
        }
        t.exact[i] = bit;
    }
    t.index_of.sort_stable();
}

/// Per value: whether a use takes its count to another owner, which the
/// overwrite then needs no release for: a store into a place or into a
/// local that changes, an owned argument, a construction part. A value
/// that only lends, or binds a local no store, check or `&mut` changes,
/// the borrow derivation reads in place for nothing, and an in-place
/// change of it (`*s += t`, a store of a struct keeping its fields) stays
/// one. A value with a `Drop` of its own stays a copy: moved, it would
/// free the place's old value at that drop, before the store, under an
/// address std may still hold (`string_bytes(self.room)`).
fn kept_values(b: &Body, cx: &dyn OwnCx, t: &mut Tables) -> Vec<bool> {
    let mut stores = vec![0u8; b.local_ty.len()];
    for i in 0..b.len() {
        let changed = match b.tags[i] {
            Tag::Store => b.stored_local(i).map(|(l, _)| (l, 1)),
            Tag::IsUnique => b.local_in_place(b.data[i][0]).map(|l| (l, 2)),
            Tag::Ref if b.data[i][1] & crate::ir::ref_word::MUT != 0 => {
                b.local_in_place(b.data[i][0]).map(|l| (l, 2))
            }
            _ => None,
        };
        if let Some((l, k)) = changed {
            stores[l.idx()] = stores[l.idx()].saturating_add(k);
        }
    }
    let (mut kept, mut dropped) = (vec![false; b.len()], vec![false; b.len()]);
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..b.len() {
        if b.tags[i] == Tag::Drop
            && let Root::Value(v) = b.view(b.data[i][0]).root
        {
            dropped[v as usize] = true;
        }
        operands(b, i, &mut ops);
        for op in &ops {
            kept[op.value as usize] |= match b.tags[i] {
                Tag::Store if op.at == Loc::Data(1) => b
                    .stored_local(i)
                    .is_none_or(|(l, whole)| !whole || stores[l.idx()] > 1),
                _ => super::consumes(b, cx, i, op, NONE),
            };
        }
    }
    t.ops = ops;
    for (k, d) in kept.iter_mut().zip(dropped) {
        *k &= !d;
    }
    kept
}

/// What each instruction touches ([`Tables::touch`]), and the roots a use
/// takes out.
fn touches(b: &Body, cx: &dyn OwnCx, t: &mut Tables, reach: &[Reach]) {
    let n = b.len();
    t.all.clear();
    t.all.resize(n, false);
    t.touch.clear();
    t.checks.clear();
    let mut hit = std::mem::take(&mut t.scratch);
    let mut ops = std::mem::take(&mut t.ops);
    for i in 0..n {
        let (tag, a) = (b.tags[i], b.data[i][0]);
        hit.clear();
        let placed = matches!(
            tag,
            Tag::Read
                | Tag::Store
                | Tag::Ref
                | Tag::Drop
                | Tag::IsUnique
                | Tag::FlagSet
                | Tag::FlagClear
                | Tag::LoanEnd
                | Tag::OwnLoans
        );
        let mut span = 0..0;
        if placed {
            span = a..a.saturating_add(1 + b.extra.get(a as usize).copied().unwrap_or(0));
            match t.resolve(b, a, reach) {
                // The reference itself: its uses are followed.
                Some((_, s)) if s.is_empty() => {}
                Some((r, s)) => {
                    t.touched(r, if s[0] == DEREF { &s[1..] } else { &[] });
                    let own = t.keys.get(&(r, s.clone())).copied().unwrap_or(NONE);
                    // A check of a list a moved element lies in finds it
                    // unique ([the module](self)): it touches only what
                    // holds the list.
                    let check = tag == Tag::IsUnique;
                    t.overlapping(r, &s, !check, &mut |bit| hit.push(bit));
                    if check && let Some(bits) = t.under.get(&(r, wild(&s))) {
                        let at = t.at.get(&(r, wild(&s)));
                        let below = bits.iter().filter(|x| at.is_none_or(|at| !at.contains(x)));
                        t.checks.extend(below.map(|&bit| (u32_of(i), bit)));
                    }
                    if tag == Tag::Store {
                        t.exact[i] = own;
                        hit.retain(|&bit| bit != own);
                    }
                }
                None => {}
            }
            if let Some((l, _)) = b.stored_local(i) {
                let lo = t.index_of.partition_point(|&(x, _)| x < l.raw());
                hit.extend(
                    t.index_of[lo..]
                        .iter()
                        .take_while(|&&(x, _)| x == l.raw())
                        .map(|&(_, bit)| bit),
                );
            }
        }
        // A value that reaches a place, given to a call or an intrinsic,
        // touches that place there; used any other way but by a coercion,
        // which passes it on, it takes its root out.
        operands(b, i, &mut ops);
        for op in &ops {
            let inside = matches!(op.at, Loc::Extra(x) if placed && span.contains(&x));
            let Some((r, s, _)) = reach[op.value as usize].clone() else {
                continue;
            };
            if inside || op.role == Role::Dropped || tag == Tag::Coerce {
                continue;
            }
            let calls = matches!(
                tag,
                Tag::Call | Tag::CallValue | Tag::DefaultCall | Tag::Hook | Tag::Intrinsic
            );
            // A callee given all of the referent touches the fields its
            // summary names ([`OwnCx::param_fields`]).
            let callee = (tag == Tag::Call)
                .then(|| crate::ir::Callee::from_words(b.record(a)))
                .flatten();
            let whole = s.len() <= 1 && s.iter().all(|&w| w == DEREF);
            let mut fields = std::mem::take(&mut t.callee_fields);
            let summed = match (whole, op.role, callee) {
                (true, Role::Arg(k), Some(c)) => cx.param_fields(&c, k as usize, &mut fields),
                _ => false,
            };
            if calls && summed {
                for &f in &fields {
                    t.overlapping(r, &[DEREF, f], true, &mut |bit| hit.push(bit));
                    t.touched(r, &[f]);
                }
            } else if calls {
                t.overlapping(r, &s, true, &mut |bit| hit.push(bit));
                t.touched(r, s.get(1..).unwrap_or(&[]));
            }
            t.callee_fields = fields;
            if !calls || cx.holds_ref(b.ty[i]) {
                t.out[r as usize] = true;
            }
        }
        t.all[i] |= is_suspension(tag) || tag == Tag::Return;
        hit.sort_stable();
        hit.dedup();
        t.touch.extend(hit.iter().map(|&bit| (u32_of(i), bit)));
    }
    t.scratch = hit;
    t.ops = ops;
}

/// The bits of the (instruction, bit) rows of `rows` at `x`.
fn rows_at(rows: &[(u32, u32)], x: u32) -> impl Iterator<Item = u32> + '_ {
    let lo = rows.partition_point(|&(at, _)| at < x);
    rows[lo..]
        .iter()
        .take_while(move |&&(at, _)| at == x)
        .map(|&(_, bit)| bit)
}

/// The liveness walk: a bit is live where its place may be seen before a
/// store refills it.
impl Backward for Tables {
    fn recording(&mut self, record: bool) {
        self.record = record;
    }

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, live: usize) {
        let i = x as usize;
        let bit = self.exact[i];
        if bit != NONE && b.tags[i] == Tag::Read && self.record {
            self.last[i] = !s.get(live, bit);
        }
        if bit != NONE && b.tags[i] == Tag::Store {
            s.set(live, bit, false);
        }
        if self.all[i] {
            s.row_mut(live).fill(u64::MAX);
        }
        for bit in rows_at(&self.touch, x) {
            s.set(live, bit, true);
        }
    }

    fn uses(&mut self, _: &Body, _: u32, _: &mut BitArena, _: usize) {}

    /// The caller reads every place behind its references.
    fn end(&mut self, _: &Body, _: u32, s: &mut BitArena, live: usize) {
        s.row_mut(live).fill(u64::MAX);
    }
}

/// The forward check of the overwrites: per bit `k`, whether the place may
/// be moved out (`k`) and whether it may hold its value (`K + k`).
struct Check<'a> {
    t: &'a mut Tables,
    moved: &'a [u32],
}

impl Forward for Check<'_> {
    // An owned body has no cleanup suites (`super::scopes`).
    const SUITES: Suites = Suites::FromEnd { union: true };
    const ALL_ROUNDS: bool = true;

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        let (i, t) = (x as usize, &mut *self.t);
        let k = u32_of(t.bit_root.len());
        let moved = |s: &BitArena, bit: u32| s.get(st, bit) && !s.get(st, k + bit);
        if matches!(b.tags[i], Tag::Read | Tag::Store | Tag::Ref | Tag::IsUnique)
            && let Root::Local(l) = b.view(b.data[i][0]).root
            && let Some(&bit) = t.holder.get(l as usize).filter(|&&h| h != NONE)
            && t.init[l as usize] != x
        {
            t.outside[l as usize] |= !moved(s, bit);
        }
        if b.tags[i] == Tag::IsUnique
            && b.data[i][1] == 0
            && let Some(bit) = rows_at(&t.checks, x).find(|&bit| moved(s, bit))
        {
            t.unique_by[i] = bit;
        }
        // A move leaves its place out; a store of an exact place fills it.
        let bit = t.exact[i];
        let store = b.tags[i] == Tag::Store;
        if bit == NONE || !store && self.moved.binary_search(&x).is_err() {
            return;
        }
        if store {
            let (m, h) = (s.get(st, bit), s.get(st, k + bit));
            t.reached[i] |= u8::from(m) | (u8::from(h) << 1);
            t.mixed[bit as usize] |= m && h;
        }
        s.set(st, bit, !store);
        s.set(st, k + bit, store);
    }

    fn enter(&mut self, _: &Body, _: u32, _: &mut BitArena, _: usize) {}
}

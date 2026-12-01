//! Store narrowing after inlining, on TIR, before the ownership passes
//! (lane 394). Code ported from Go copies a value out of a container,
//! changes it and stores it back: `let mut c = xs[i]; c.a += 1;
//! xs[i] = c`. Language semantics copy the whole value both ways, so
//! the store retains each counted part of `c`, makes the buffer unique,
//! releases each counted part it replaces and writes every field, where
//! `xs[i].a += 1` writes one field. This pass writes only the parts that
//! may differ: a store whose value is known equal, part by part, to what
//! its place already holds becomes the stores of the parts that changed,
//! or nothing. The unchanged parts then carry no count operation at all,
//! since nothing reads or writes them.
//!
//! The known-equal facts, in one forward walk in evaluation order:
//!
//! - A `Read` of a place `Q` (a list element, a map value, a field
//!   through a reference, a local's part) gives a value equal to `Q`'s
//!   content while no write may reach `Q`: the walk keys `Q` by its root
//!   (a local with its store count, a global, a value) and its steps,
//!   element indices by value (a constant, or a local read between two
//!   of its stores).
//! - A store of such a value into local `c` makes `c` a copy of `Q`; a
//!   later store into part `p` of `c`, or an operation that may change
//!   `p` (an intrinsic given `[$c p]`), records `p` as changed. A `Ref`
//!   or a capture of `c` disqualifies it.
//! - A store into a place keyed as `Q` of `c`, of a part of `c`, or of a
//!   struct built from such parts writes only the changed parts; a map
//!   store at a key whose entry the copy read writes the entry's place.
//!
//! What may write `Q`, ends every fact (the epoch `g`): a store or `Ref`
//! that is not into a plain local, a call, a suspension, an intrinsic
//! that changes its operands, a cleanup scope. A fact dies at the end of
//! the block that made it (a branch's arm may not run), and a fact from
//! before a loop is not used inside it (its later rounds see the round's
//! own writes, made after the store in walk order).
//!
//! Prior art: Swift's SIL keeps both copies of the same code at `-O`
//! (`load [copy]` and `store [assign]`, two `retain_value` and two
//! `release_value` after `OwnershipModelEliminator`); its in-place form is
//! the `modify` accessor, a language feature. rustc keeps the `clone` and
//! the `drop` of the old element in MIR. LLVM's `DeadStoreElimination` and
//! `MemCpyOpt` remove a store of a value loaded from the same address with
//! no clobber between, and SROA splits aggregates into fields: this pass
//! is that store-of-loaded-value rule on TIR's aggregate places, done
//! before the counts exist, so the counts never appear.
//!
//! Cost: linear in the body's instructions and place words, times the
//! number of changed parts recorded for one local (at most the leaves of
//! its type): one walk with an explicit stack, keys compared once per
//! narrowed store, one splice.

use hd_base::LocalId;
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, Place, PlaceRoot, Proj, ReadMode, Ref, Tag, Topology, Word, place,
    slots, u32_of,
};
use hd_tir::own::BatchInsert;
use hd_types::Ty;

/// A copy's source: its place key, and the epoch and loop tick of the read.
#[derive(Clone)]
struct Src {
    key: Vec<u32>,
    g: u32,
    tick: u32,
}

/// A local holding a copy of a place, and the parts of it that changed:
/// field paths with their types; `whole` when one is unknown.
#[derive(Clone)]
struct Copy {
    src: Src,
    changed: Vec<(Vec<u32>, Ty)>,
    whole: bool,
}

impl Copy {
    fn change(&mut self, path: &[u32], ty: Option<Ty>) {
        let Some(ty) = ty.filter(|_| !path.is_empty()) else {
            self.whole = true;
            return;
        };
        if self.changed.iter().any(|(q, _)| path.starts_with(q)) {
            return;
        }
        self.changed.retain(|(q, _)| !q.starts_with(path));
        self.changed.push((path.to_vec(), ty));
    }
}

/// One store a narrowed store writes: its field steps under the place,
/// and its value, existing or read from a local's part.
enum Val {
    Value(u32),
    /// A part of local `.0`, read where read `.3` read all of it.
    Part(LocalId, Vec<u32>, Ty, u32),
}

/// The stores a narrowed store makes: each part's field steps and value.
type Parts = Vec<(Vec<Proj>, Val)>;

enum Diff {
    Same,
    Whole,
    Parts(Parts),
}

const K_CONST: u32 = 0;
const K_LOCAL: u32 = 1;
const K_VALUE: u32 = 2;
const K_GLOBAL: u32 = 3;
const K_ENTRY: u32 = 4;
const S_FIELD: u32 = 10;
const S_DEREF: u32 = 11;
const S_ELEM: u32 = 12;
const S_VARIANT: u32 = 13;

struct Walk<'a> {
    b: &'a Body,
    /// Whether an instance copies a value of each type: a read of a value
    /// no instance copies moves it out, so it is no copy of its place.
    copyable: &'a dyn Fn(Ty) -> bool,
    n: usize,
    /// The write epoch, and the loop tick (one per loop entered).
    g: u32,
    tick: u32,
    floors: Vec<u32>,
    /// Each local's store count, and the copy it holds.
    stores: Vec<u32>,
    copies: Vec<Option<Copy>>,
    pinned: Vec<bool>,
    /// The locals a block made copies in, block by block.
    made: Vec<LocalId>,
    /// Per value: its local's store count when it read one, and the source
    /// of a place read.
    stamp: Vec<u32>,
    read: Vec<Option<Src>>,
    /// Map entries by their map's key and key value.
    entries: hd_base::HashMap<Vec<u32>, u32>,
    /// The narrowed stores: (store, writes), `writes` empty for none.
    out: Vec<(usize, Parts)>,
}

fn value(w: u32, n: usize) -> Option<usize> {
    (w & Ref::CONST_BIT == 0 && (w as usize) < n).then_some(w as usize)
}

impl Walk<'_> {
    fn floor(&self) -> u32 {
        self.floors.last().copied().unwrap_or(0)
    }

    fn alive(&self, s: &Src) -> bool {
        s.g == self.g && s.tick >= self.floor()
    }

    /// The key words of value `w`: a constant, a local read between two
    /// stores, a map entry, or the value itself.
    fn vkey(&mut self, w: u32, out: &mut Vec<u32>) {
        let Some(mut x) = value(w, self.n) else {
            out.extend([K_CONST, w]);
            return;
        };
        while self.b.same_value_coercion(x)
            && let Some(y) = value(self.b.data[x][0], self.n)
        {
            x = y;
        }
        if let Some(l) = self.b.local_read(x) {
            out.extend([K_LOCAL, l.raw(), self.stamp[x]]);
        } else if self.b.tags[x] == Tag::Intrinsic
            && IntrinsicOp::from_u32(self.b.data[x][0]) == Some(IntrinsicOp::MapEntry)
            && let [m, k] = *self.b.record(self.b.data[x][1])
            && let Some(id) = self.entry(m, k)
        {
            out.extend([K_ENTRY, id]);
        } else {
            out.extend([K_VALUE, u32_of(x)]);
        }
    }

    /// The number of the entry of key `k` in the map value `m` reads,
    /// while no write may have changed the map since.
    fn entry(&mut self, m: u32, k: u32) -> Option<u32> {
        let src = self.read.get(value(m, self.n)?)?.clone()?;
        if !self.alive(&src) {
            return None;
        }
        let mut key = src.key;
        self.vkey(k, &mut key);
        let next = u32_of(self.entries.len());
        Some(*self.entries.entry(key).or_insert(next))
    }

    /// The key of place `p` now, and the source of its value root.
    fn key(&mut self, p: &Place) -> Option<(Vec<u32>, Option<Src>)> {
        let mut k = Vec::with_capacity(3 + 2 * p.proj.len());
        let mut root = None;
        match p.root {
            PlaceRoot::Local(l) => k.extend([K_LOCAL, l.raw(), self.stores[l.idx()]]),
            PlaceRoot::Global(d, t) => k.extend([K_GLOBAL, d.raw(), t.0]),
            // A value read from a place is that place's content while no
            // write may have changed it; after one, it is only itself.
            PlaceRoot::Value(r) => match value(r.0, self.n)
                .and_then(|x| self.read[x].clone())
                .filter(|s| self.alive(s))
            {
                Some(s) => {
                    k.extend_from_slice(&s.key);
                    root = Some(s);
                }
                None => self.vkey(r.0, &mut k),
            },
            PlaceRoot::Frame(_) | PlaceRoot::Ptr(_) => return None,
        }
        for s in &p.proj {
            match *s {
                Proj::Field(f) => k.extend([S_FIELD, f]),
                Proj::Deref => k.push(S_DEREF),
                Proj::Elem(r) => {
                    k.push(S_ELEM);
                    self.vkey(r.0, &mut k);
                }
                Proj::Variant(v) => k.extend([S_VARIANT, v]),
            }
        }
        Some((k, root))
    }

    /// Whether `v` stored into the place keyed `k` writes what the place
    /// holds, and if not, which parts differ: a read of the place itself,
    /// or of a local copy of it or a part of one, or a struct built of
    /// such reads (one level: a nested literal is stored whole).
    fn diff(&self, k: &[u32], v: u32) -> Diff {
        let Some(x) = value(v, self.n) else {
            return Diff::Whole;
        };
        let x = self.through_wrappers(x);
        if self.b.tags[x] != Tag::NewStruct {
            return self.diff_read(k, x);
        }
        let mut parts = Vec::new();
        let mut kept = false;
        let mut sub = k.to_vec();
        let base = sub.len();
        for (f, &w) in self.b.record(self.b.data[x][1]).iter().enumerate() {
            let f = u32_of(f);
            sub.truncate(base);
            sub.extend([S_FIELD, f]);
            let at = vec![Proj::Field(f)];
            let y = value(w, self.n).map(|y| self.through_wrappers(y));
            match y.map_or(Diff::Whole, |y| self.diff_read(&sub, y)) {
                Diff::Same => kept = true,
                Diff::Whole => parts.push((at, Val::Value(w))),
                Diff::Parts(ps) => {
                    kept = true;
                    parts.extend(ps.into_iter().map(|(q, v)| {
                        let mut path = at.clone();
                        path.extend(q);
                        (path, v)
                    }));
                }
            }
        }
        match (kept, parts.is_empty()) {
            (false, _) => Diff::Whole,
            (true, true) => Diff::Same,
            (true, false) => Diff::Parts(parts),
        }
    }

    /// The value an inlined call's wrapper scope gives, through nested
    /// wrappers.
    fn through_wrappers(&self, mut x: usize) -> usize {
        while let Some(y) = self.b.wrapper_value(x).and_then(|w| value(w, self.n)) {
            x = y;
        }
        x
    }

    fn diff_read(&self, k: &[u32], x: usize) -> Diff {
        let b = self.b;
        if b.tags[x] != Tag::Read {
            return Diff::Whole;
        }
        if let Some(s) = &self.read[x]
            && self.alive(s)
            && s.key == k
        {
            return Diff::Same;
        }
        let Some(p) = b.decode_place(b.data[x][0]) else {
            return Diff::Whole;
        };
        let PlaceRoot::Local(l) = p.root else {
            return Diff::Whole;
        };
        let Some(c) = &self.copies[l.idx()] else {
            return Diff::Whole;
        };
        let mut path = Vec::with_capacity(p.proj.len());
        let mut want = c.src.key.clone();
        for s in &p.proj {
            let Proj::Field(f) = *s else {
                return Diff::Whole;
            };
            path.push(f);
            want.extend([S_FIELD, f]);
        }
        if self.stamp[x] != self.stores[l.idx()]
            || !self.alive(&c.src)
            || want != k
            || c.whole
            || c.changed.iter().any(|(q, _)| path.starts_with(q))
        {
            return Diff::Whole;
        }
        let parts: Vec<_> = (c.changed.iter())
            .filter(|(q, _)| q.starts_with(&path))
            .map(|(q, t)| {
                let at = q[path.len()..].iter().map(|&f| Proj::Field(f));
                (at.collect(), Val::Part(l, q.clone(), *t, u32_of(x)))
            })
            .collect();
        if parts.is_empty() {
            Diff::Same
        } else {
            Diff::Parts(parts)
        }
    }

    /// Records that `w`, if a read of a local copy's part, may change it.
    fn touch(&mut self, w: u32) {
        let Some(x) = value(w, self.n) else { return };
        if self.b.tags[x] != Tag::Read {
            return;
        }
        let Some(p) = self.b.decode_place(self.b.data[x][0]) else {
            return;
        };
        if let PlaceRoot::Local(l) = p.root {
            self.local_write(l, &p.proj, Some(self.b.ty[x]));
        }
    }

    /// A write into part `proj` of local `l`, of type `ty`; a write any
    /// reference may see when a `Ref` or a capture reaches `l`.
    fn local_write(&mut self, l: LocalId, proj: &[Proj], ty: Option<Ty>) {
        self.stores[l.idx()] += 1;
        if self.pinned[l.idx()] {
            self.g += 1;
        }
        if let Some(c) = &mut self.copies[l.idx()] {
            let path: Vec<u32> = proj
                .iter()
                .map_while(|s| match *s {
                    Proj::Field(f) => Some(f),
                    _ => None,
                })
                .collect();
            c.change(&path, ty.filter(|_| path.len() == proj.len()));
        }
    }

    fn step(&mut self, i: usize) {
        let b = self.b;
        match b.tags[i] {
            Tag::Read => {
                let word = b.data[i][0];
                if let Some(l) = b.local_read(i) {
                    self.stamp[i] = self.stores[l.idx()];
                    return;
                }
                let Some(p) = b.decode_place(word) else {
                    return;
                };
                if let PlaceRoot::Local(l) = p.root {
                    self.stamp[i] = self.stores[l.idx()];
                }
                if (self.copyable)(b.ty[i])
                    && let Some((key, root)) = self.key(&p)
                {
                    let (g, tick) = root.map_or((self.g, self.tick), |s| (s.g, s.tick));
                    self.read[i] = Some(Src { key, g, tick });
                }
            }
            Tag::Store => {
                let (word, v) = (b.data[i][0], b.data[i][1]);
                if word & place::BARE_LOCAL != 0 {
                    let l = LocalId::from_raw(word & !place::BARE_LOCAL);
                    self.stores[l.idx()] += 1;
                    self.g += u32::from(self.pinned[l.idx()]);
                    self.made.push(l);
                    self.copies[l.idx()] =
                        (!self.pinned[l.idx()]).then(|| self.copy_of(v)).flatten();
                    return;
                }
                let Some(p) = b.decode_place(word) else {
                    self.g += 1;
                    return;
                };
                if let Some((k, _)) = self.key(&p)
                    && !matches!(p.root, PlaceRoot::Local(l) if self.copies[l.idx()].is_some())
                {
                    self.narrow(i, &k, v);
                }
                if let PlaceRoot::Local(l) = p.root {
                    let ty = match value(v, self.n) {
                        Some(x) => b.ty[x],
                        None => b
                            .consts
                            .get((v & !Ref::CONST_BIT) as usize)
                            .map_or(Ty::POISON, |c| c.0),
                    };
                    self.local_write(l, &p.proj, Some(ty).filter(|&t| t != Ty::POISON));
                }
                if !matches!(p.root, PlaceRoot::Local(_)) || p.proj.contains(&Proj::Deref) {
                    self.g += 1;
                }
            }
            Tag::Ref => {
                if let Some(p) = b.decode_place(b.data[i][0])
                    && let PlaceRoot::Local(l) = p.root
                {
                    self.local_write(l, &p.proj, None);
                }
                self.g += 1;
            }
            Tag::Intrinsic => match IntrinsicOp::from_u32(b.data[i][0]) {
                Some(
                    IntrinsicOp::ListLen
                    | IntrinsicOp::MapLen
                    | IntrinsicOp::MapGet
                    | IntrinsicOp::StrIndex
                    | IntrinsicOp::StrConcat
                    | IntrinsicOp::StrEq
                    | IntrinsicOp::MapSlots
                    | IntrinsicOp::MapSlotNext
                    | IntrinsicOp::MapEntry,
                ) => {}
                Some(IntrinsicOp::MapSet) => {
                    if let [m, k, v] = *b.record(b.data[i][1])
                        && let Some(id) = self.entry(m, k)
                        && let Some(s) = value(m, self.n).and_then(|x| self.read[x].clone())
                    {
                        let mut key = s.key;
                        key.extend([S_ELEM, K_ENTRY, id]);
                        self.narrow(i, &key, v);
                    }
                    self.change(i);
                }
                // A change of a collection in a local's part, made unique
                // first, writes no memory another place reaches.
                Some(IntrinsicOp::ListPush | IntrinsicOp::ListReserve | IntrinsicOp::MapRemove) => {
                    self.change(i);
                }
                _ => self.opaque(i),
            },
            Tag::Prim
            | Tag::Coerce
            | Tag::NewStruct
            | Tag::NewTuple
            | Tag::NewVariant
            | Tag::NewList
            | Tag::NewMap
            | Tag::ItemRef
            | Tag::Hole
            | Tag::Poison
            | Tag::Is
            | Tag::Break
            | Tag::Continue
            | Tag::Return
            | Tag::Unreachable
            | Tag::ToArm
            | Tag::RefIdentity => {}
            _ => self.opaque(i),
        }
    }

    /// A change of the collection intrinsic `i`'s first operand: when it
    /// is a local's part, made unique first, no other place sees it.
    fn change(&mut self, i: usize) {
        let w = self.b.record(self.b.data[i][1])[0];
        if self.local_part(w) {
            self.touch(w);
        } else {
            self.opaque(i);
        }
    }

    /// Whether `w` reads a part of a local through no reference.
    fn local_part(&self, w: u32) -> bool {
        value(w, self.n).is_some_and(|x| {
            self.b.tags[x] == Tag::Read
                && self.b.decode_place(self.b.data[x][0]).is_some_and(|p| {
                    matches!(p.root, PlaceRoot::Local(_))
                        && p.proj.iter().all(|s| matches!(s, Proj::Field(_)))
                })
        })
    }

    /// An instruction that may write memory and any part it is given.
    fn opaque(&mut self, i: usize) {
        let mut parts = Vec::new();
        slots(self.b, i, |_, w, word| {
            if matches!(word, Word::Value(_)) {
                parts.push(w);
            }
        });
        for w in parts {
            self.touch(w);
        }
        self.g += 1;
    }

    /// What a store of `v` into local makes it a copy of.
    fn copy_of(&self, v: u32) -> Option<Copy> {
        let x = value(v, self.n)?;
        if let Some(d) = self.b.local_read(x) {
            let c = self.copies[d.idx()].clone()?;
            return (self.stamp[x] == self.stores[d.idx()]).then_some(c);
        }
        let src = self.read[x].clone()?;
        Some(Copy {
            src,
            changed: Vec::new(),
            whole: false,
        })
    }

    fn narrow(&mut self, i: usize, k: &[u32], v: u32) {
        match self.diff(k, v) {
            Diff::Whole => {}
            Diff::Same => self.out.push((i, Vec::new())),
            Diff::Parts(ps) => self.out.push((i, ps)),
        }
    }
}

/// Runs the pass over `b`; whether it changed anything.
///
/// # Errors
/// A malformed body the splice cannot renumber.
pub fn run(b: &mut Body, copies: &dyn Fn(Ty) -> bool) -> Result<bool, String> {
    let n = b.len();
    let locals = b.local_ty.len();
    if !(0..n).any(|i| {
        (b.tags[i] == Tag::Store && b.data[i][0] & place::BARE_LOCAL == 0)
            || (b.tags[i] == Tag::Intrinsic
                && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::MapSet))
    }) {
        return Ok(false);
    }
    let mut pinned = vec![false; locals];
    for c in &b.cap_local {
        pinned[c.idx()] = true;
    }
    for i in 0..n {
        if b.tags[i] == Tag::Ref
            && let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(l) = p.root
        {
            pinned[l.idx()] = true;
        }
    }
    let topo = Topology::new(b);
    let mut w = Walk {
        b,
        copyable: copies,
        n,
        g: 0,
        tick: 0,
        floors: Vec::new(),
        stores: vec![0; locals],
        copies: vec![None; locals],
        pinned,
        made: Vec::new(),
        stamp: vec![NONE; n],
        read: vec![None; n],
        entries: hd_base::HashMap::default(),
        out: Vec::new(),
    };
    walk(&mut w, &topo);
    let out = std::mem::take(&mut w.out);
    if out.is_empty() {
        return Ok(false);
    }
    rewrite(b, &topo, out)
}

/// What the walk does next: a block's members from a position, entering
/// a block, the end of a block (forgetting the copies made in it from
/// `made`'s mark), a loop's end, or the write a cleanup scope may make.
enum Task {
    Members(usize, usize),
    Enter(usize, Kind),
    Leave(usize),
    LoopEnd,
    Opaque,
}

/// How a block runs: in place, always to its end or its own last `Break`
/// (its copies hold after it); as one arm of several, or with a way out
/// past code it skips (they do not); or as a loop's body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Seq,
    Arm,
    Loop,
}

fn walk(w: &mut Walk<'_>, topo: &Topology) {
    let b = w.b;
    let Some(&root) = b.sub_root.first() else {
        return;
    };
    // The `Break`s to each block but its own last member.
    let mut exits = vec![0u32; w.n];
    for i in 0..w.n {
        if b.tags[i] == Tag::Break
            && let Some(&blk) = b.label_inst.get(b.data[i][0] as usize)
            && let Some(e) = exits.get_mut(blk as usize)
            && b.tags[blk as usize] == Tag::Block
            && b.record(b.data[blk as usize][0]).last() != Some(&u32_of(i))
        {
            *e += 1;
        }
    }
    let mut stack = vec![Task::Enter(root as usize, Kind::Arm)];
    while let Some(t) = stack.pop() {
        match t {
            Task::Enter(blk, kind) => {
                if kind == Kind::Loop {
                    w.tick += 1;
                    w.floors.push(w.tick);
                    stack.push(Task::LoopEnd);
                }
                if kind != Kind::Seq || exits[blk] != 0 {
                    stack.push(Task::Leave(w.made.len()));
                }
                stack.push(Task::Members(blk, 0));
            }
            Task::Leave(mark) => {
                for l in w.made.drain(mark..) {
                    w.copies[l.idx()] = None;
                }
            }
            Task::LoopEnd => {
                w.floors.pop();
            }
            Task::Opaque => w.g += 1,
            Task::Members(blk, at) => {
                let members = b.record(b.data[blk][0]);
                let Some(&x) = members.get(at) else { continue };
                stack.push(Task::Members(blk, at + 1));
                let x = x as usize;
                if b.tags[x] == Tag::Block {
                    if topo.owner[x] == NONE {
                        stack.push(Task::Enter(x, Kind::Seq));
                    }
                    continue;
                }
                let mut blocks = Vec::new();
                slots(b, x, |_, s, word| {
                    if word == Word::Block && b.tags.get(s as usize) == Some(&Tag::Block) {
                        blocks.push(s as usize);
                    }
                });
                if blocks.is_empty() {
                    w.step(x);
                    continue;
                }
                let kind = match b.tags[x] {
                    Tag::Loop => Kind::Loop,
                    // A scope with no cleanup runs its block in place.
                    Tag::Scope if b.record(b.data[x][1]).is_empty() => Kind::Seq,
                    Tag::If | Tag::Match | Tag::SwitchTag | Tag::SwitchInt | Tag::And | Tag::Or => {
                        Kind::Arm
                    }
                    _ => {
                        w.opaque(x);
                        stack.push(Task::Opaque);
                        Kind::Arm
                    }
                };
                for &blk in blocks.iter().rev() {
                    stack.push(Task::Enter(blk, kind));
                }
            }
        }
    }
}

/// Replaces each narrowed store by the stores of its parts, and deletes
/// the whole value it no longer stores when nothing else uses it.
fn rewrite(b: &mut Body, topo: &Topology, out: Vec<(usize, Parts)>) -> Result<bool, String> {
    let n = b.len();
    let mut uses = vec![0u32; n];
    for i in 0..n {
        slots(b, i, |_, w, word| {
            if matches!(word, Word::Value(_) | Word::Provider | Word::ProviderRef)
                && let Some(x) = value(w, n)
            {
                uses[x] += 1;
            }
        });
    }
    let mut inserts = Vec::new();
    let mut removed = Vec::new();
    let mut dead = Vec::new();
    for (s, parts) in out {
        let (blk, pos, syn) = (topo.blk[s], topo.pos[s], b.syn[s]);
        let (target, stored) = if b.tags[s] == Tag::Store {
            (b.decode_place(b.data[s][0]), b.data[s][1])
        } else {
            // A map store at a key whose entry is known writes the entry's
            // place, looked up just before, as `m[k].a = x` does.
            let [m, k, v] = *b.record(b.data[s][1]) else {
                continue;
            };
            dead.extend([m, k]);
            let map = value(m, n).and_then(|x| b.decode_place(b.data[x][0]));
            if !parts.is_empty() {
                let ops = b.push_record(&[m, k]);
                inserts.push(BatchInsert {
                    block: blk,
                    pos,
                    tag: Tag::Intrinsic,
                    data: [IntrinsicOp::MapEntry as u32, ops],
                    ty: Ty::prim(hd_types::Prim::Usize),
                    syn,
                });
                for x in [m, k].into_iter().filter_map(|x| value(x, n)) {
                    uses[x] += 1;
                }
            }
            let entry = Ref(u32_of(n + inserts.len()) - 1);
            (
                map.map(|mut p| {
                    p.proj.push(Proj::Elem(entry));
                    p
                }),
                v,
            )
        };
        let Some(target) = target else { continue };
        for (path, val) in parts {
            let mut p = target.clone();
            p.proj.extend(path);
            let at = b.push_record(&p.words().ok_or("narrow: a bare target")?);
            let v = match val {
                Val::Value(x) => {
                    if let Some(y) = value(x, n) {
                        uses[y] += 1;
                    }
                    x
                }
                Val::Part(l, q, ty, at) => {
                    let src = Place {
                        root: PlaceRoot::Local(l),
                        proj: q.iter().map(|&f| Proj::Field(f)).collect(),
                    };
                    let word = b.push_record(&src.words().ok_or("narrow: a bare part")?);
                    let at = at as usize;
                    inserts.push(BatchInsert {
                        block: topo.blk[at],
                        pos: topo.pos[at],
                        tag: Tag::Read,
                        data: [word, ReadMode::Use as u32],
                        ty,
                        syn,
                    });
                    u32_of(n + inserts.len() - 1)
                }
            };
            inserts.push(BatchInsert {
                block: blk,
                pos,
                tag: Tag::Store,
                data: [at, v],
                ty: Ty::VOID,
                syn,
            });
        }
        removed.push(u32_of(s));
        dead.push(stored);
    }
    let mut gone = vec![false; n];
    for &s in &removed {
        gone[s as usize] = true;
    }
    // The values only the removed stores used: local reads and the
    // structs built of them, which have no effect.
    while let Some(w) = dead.pop() {
        let Some(x) = value(w, n) else { continue };
        uses[x] -= 1;
        let pure = matches!(b.tags[x], Tag::NewStruct)
            || (b.tags[x] == Tag::Read
                && b.decode_place(b.data[x][0]).is_some_and(|p| {
                    matches!(p.root, PlaceRoot::Local(_))
                        && p.proj.iter().all(|s| matches!(s, Proj::Field(_)))
                }));
        if uses[x] != 0 || gone[x] || !pure {
            continue;
        }
        gone[x] = true;
        removed.push(u32_of(x));
        if b.tags[x] == Tag::NewStruct {
            dead.extend_from_slice(b.record(b.data[x][1]));
        }
    }
    hd_tir::own::edit_batch(b, topo, &inserts, &removed)?;
    Ok(true)
}

//! Store narrowing after inlining, before the ownership passes (lane
//! 394). `let mut c = xs[i]; c.a += 1; xs[i] = c` copies the whole value
//! both ways: the store retains every counted part of `c`, releases
//! every part it replaces and writes every field, where `xs[i].a += 1`
//! writes one. A store whose value is known equal, part by part, to what
//! its place holds becomes the stores of the parts that changed, or none,
//! so the parts it leaves carry no count at all.
//!
//! One walk in the body's preorder ([`Nest`]) keys each place read by
//! its root (a local with its store count, a global, a value), steps and
//! element indices (a constant, a local read between two of its stores,
//! a map entry). A local stored from such a read is a copy of that place,
//! and each later write into a part of it records the part as changed.
//! A store into the copy's place of the copy, a part of it, or a struct
//! built of such reads, writes only the changed parts; a map store at a
//! known entry writes the entry's place, as `m[k].a = x` does.
//!
//! The facts hold while nothing may write the source: any store or `Ref`
//! but into a plain local, a call, a suspension, an intrinsic changing a
//! non-local operand, or a block run by anything but a branch, a loop or
//! a wrapper scope, from its start to its end, ends all of them (the
//! epoch `g`). The copy's store must dominate its read, and the source's
//! read must lie in every loop around the store, so no later round's
//! write is missed. A local a `Ref` or a capture reaches is no copy.
//!
//! Prior art: `swiftc -O` keeps both copies (two `retain_value`, two
//! `release_value` after `OwnershipModelEliminator`); its in-place form is
//! the `modify` accessor. rustc's MIR keeps the `clone` and the `drop`.
//! This is LLVM's `DeadStoreElimination` rule (a store of a value loaded
//! from the same address with no clobber between) on TIR's aggregate
//! places, before the counts exist.
//!
//! Cost: linear in instructions and place words, times the changed paths
//! one local records (at most its type's leaves); one splice.

use hd_base::LocalId;
use hd_tir::ir::{
    Body, IntrinsicOp, NONE, Nest, Place, PlaceRoot, Proj, ReadMode, Ref, Tag, Topology, Word,
    place, slots, u32_of,
};
use hd_tir::own::BatchInsert;
use hd_types::Ty;

/// A place's key, the epoch of its read, and the read.
#[derive(Clone)]
struct Src {
    key: Vec<u32>,
    g: u32,
    at: u32,
}

/// A local copied from a place by store `at`: its changed field paths
/// with their types, `whole` once one is unknown.
#[derive(Clone)]
struct Copy {
    src: Src,
    at: u32,
    changed: Vec<(Vec<u32>, Ty)>,
    whole: bool,
}

/// A part a narrowed store writes: a value, or local `.0`'s path `.1` of
/// type `.2`, read where read `.3` read all of it.
enum Val {
    Value(u32),
    Part(LocalId, Vec<u32>, Ty, u32),
}

type Parts = Vec<(Vec<Proj>, Val)>;

// Key words: a value's kind, then its words; a step's kind (10 to 13).
const K_CONST: u32 = 0;
const K_LOCAL: u32 = 1;
const K_VALUE: u32 = 2;
const K_ENTRY: u32 = 3;

/// Whether instructions of tag `t` write nothing and run their blocks in
/// place.
fn pure(t: Tag) -> bool {
    use Tag::{And, Block, Break, Coerce, Continue, Hole, If, Is, ItemRef, Loop, Match, NewList};
    use Tag::{NewMap, NewStruct, NewTuple, NewVariant, Or, Poison, Prim, RefIdentity, Return};
    use Tag::{SwitchInt, SwitchTag, ToArm, Unreachable};
    matches!(
        t,
        Prim | Coerce
            | NewStruct
            | NewTuple
            | NewVariant
            | NewList
            | NewMap
            | ItemRef
            | Hole
            | Poison
            | Is
            | Break
            | Continue
            | Return
            | Unreachable
            | ToArm
            | RefIdentity
            | If
            | Match
            | SwitchTag
            | SwitchInt
            | And
            | Or
            | Block
            | Loop
    )
}

struct Walk<'a> {
    b: &'a Body,
    topo: &'a Topology,
    nest: &'a Nest,
    copyable: &'a dyn Fn(Ty) -> bool,
    n: usize,
    g: u32,
    stores: Vec<u32>,
    copies: Vec<Option<Copy>>,
    pinned: Vec<bool>,
    stamp: Vec<u32>,
    read: Vec<Option<Src>>,
    entries: hd_base::HashMap<Vec<u32>, u32>,
    out: Vec<(usize, Parts)>,
}

fn value(w: u32, n: usize) -> Option<usize> {
    (w & Ref::CONST_BIT == 0 && (w as usize) < n).then_some(w as usize)
}

fn fields(p: &[Proj]) -> Vec<u32> {
    p.iter()
        .map_while(|s| match *s {
            Proj::Field(f) => Some(f),
            _ => None,
        })
        .collect()
}

/// The local and field path value `w` reads, when it reads a local's part.
fn local_path(b: &Body, w: u32) -> Option<(LocalId, Vec<u32>)> {
    let x = value(w, b.len())?;
    let p = (b.tags[x] == Tag::Read).then(|| b.decode_place(b.data[x][0]))??;
    let (PlaceRoot::Local(l), path) = (p.root, fields(&p.proj)) else {
        return None;
    };
    (path.len() == p.proj.len()).then_some((l, path))
}

impl Walk<'_> {
    /// Whether `s` still holds at instruction `at`: no write since its
    /// read, which lies in every loop around `at`.
    fn alive(&self, s: &Src, at: usize) -> bool {
        let l = self.topo.loop_of[at];
        s.g == self.g && (l == NONE || self.nest.in_loop(s.at, l))
    }

    fn vkey(&mut self, w: u32, out: &mut Vec<u32>, at: usize) {
        let Some(mut x) = value(w, self.n) else {
            return out.extend([K_CONST, w]);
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
            && let Some(id) = self.entry(m, k, at)
        {
            out.extend([K_ENTRY, id]);
        } else {
            out.extend([K_VALUE, u32_of(x)]);
        }
    }

    /// The number of the entry of key `k` in the map `m` reads.
    fn entry(&mut self, m: u32, k: u32, at: usize) -> Option<u32> {
        let src = self.read[value(m, self.n)?].clone()?;
        if !self.alive(&src, at) {
            return None;
        }
        let mut key = src.key;
        self.vkey(k, &mut key, at);
        let next = u32_of(self.entries.len());
        Some(*self.entries.entry(key).or_insert(next))
    }

    /// The key of place `p` at instruction `at`.
    fn key(&mut self, p: &Place, at: usize) -> Option<Vec<u32>> {
        let mut k = Vec::with_capacity(3 + 2 * p.proj.len());
        match p.root {
            PlaceRoot::Local(l) => k.extend([K_LOCAL, l.raw(), self.stores[l.idx()]]),
            PlaceRoot::Global(d, t) => k.extend([K_VALUE + 2, d.raw(), t.0]),
            PlaceRoot::Value(r) => self.vkey(r.0, &mut k, at),
            PlaceRoot::Frame(_) | PlaceRoot::Ptr(_) => return None,
        }
        for s in &p.proj {
            match *s {
                Proj::Field(f) => k.extend([10, f]),
                Proj::Deref => k.push(11),
                Proj::Elem(r) => {
                    k.push(12);
                    self.vkey(r.0, &mut k, at);
                }
                Proj::Variant(v) => k.extend([13, v]),
            }
        }
        Some(k)
    }

    /// What storing `v` at `s` into the place keyed `k` changes: `None`
    /// for all of it, else the parts (none when it holds `v` already).
    fn diff(&self, k: &[u32], v: u32, s: usize) -> Option<Parts> {
        let x = self.through_wrappers(value(v, self.n)?);
        if self.b.tags[x] != Tag::NewStruct {
            return self.diff_read(k, x, s);
        }
        let (mut parts, mut kept) = (Vec::new(), false);
        let mut sub = k.to_vec();
        for (f, &w) in self.b.record(self.b.data[x][1]).iter().enumerate() {
            sub.truncate(k.len());
            sub.extend([10, u32_of(f)]);
            let head = Proj::Field(u32_of(f));
            match value(w, self.n).and_then(|y| self.diff_read(&sub, self.through_wrappers(y), s)) {
                None => parts.push((vec![head], Val::Value(w))),
                Some(ps) => {
                    kept = true;
                    parts.extend(
                        ps.into_iter()
                            .map(|(q, v)| (std::iter::once(head).chain(q).collect(), v)),
                    );
                }
            }
        }
        kept.then_some(parts)
    }

    fn through_wrappers(&self, mut x: usize) -> usize {
        while let Some(y) = self.b.wrapper_value(x).and_then(|w| value(w, self.n)) {
            x = y;
        }
        x
    }

    fn diff_read(&self, k: &[u32], x: usize, s: usize) -> Option<Parts> {
        let b = self.b;
        if b.tags[x] != Tag::Read {
            return None;
        }
        if let Some(r) = &self.read[x]
            && self.alive(r, s)
            && r.key == k
        {
            return Some(Vec::new());
        }
        let (l, path) = local_path(b, u32_of(x))?;
        let c = self.copies[l.idx()].as_ref()?;
        let mut want = c.src.key.clone();
        for &f in &path {
            want.extend([10, f]);
        }
        let ok = self.stamp[x] == self.stores[l.idx()]
            && self.nest.dominates(self.topo, c.at, u32_of(x))
            && self.alive(&c.src, s)
            && want == k
            && !c.whole
            && !c.changed.iter().any(|(q, _)| path.starts_with(q));
        ok.then(|| {
            (c.changed.iter())
                .filter(|(q, _)| q.starts_with(&path))
                .map(|(q, t)| {
                    let at = q[path.len()..].iter().map(|&f| Proj::Field(f));
                    (at.collect(), Val::Part(l, q.clone(), *t, u32_of(x)))
                })
                .collect()
        })
    }

    /// A write into part `proj` of local `l`, of type `ty`; one any
    /// reference may see when `l` is pinned.
    fn local_write(&mut self, l: LocalId, proj: &[Proj], ty: Option<Ty>) {
        self.stores[l.idx()] += 1;
        self.g += u32::from(self.pinned[l.idx()]);
        if let Some(c) = &mut self.copies[l.idx()] {
            let path = fields(proj);
            match ty.filter(|_| !path.is_empty() && path.len() == proj.len()) {
                None => c.whole = true,
                Some(_) if c.changed.iter().any(|(q, _)| path.starts_with(q)) => {}
                Some(ty) => {
                    c.changed.retain(|(q, _)| !q.starts_with(&path));
                    c.changed.push((path, ty));
                }
            }
        }
    }

    /// `w`, read from a local's part, may change there.
    fn touch(&mut self, w: u32) {
        if let Some(x) = value(w, self.n)
            && self.b.tags[x] == Tag::Read
            && let Some(p) = self.b.decode_place(self.b.data[x][0])
            && let PlaceRoot::Local(l) = p.root
        {
            self.local_write(l, &p.proj, Some(self.b.ty[x]));
        }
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

    fn narrow(&mut self, i: usize, k: &[u32], v: u32) {
        if let Some(parts) = self.diff(k, v, i) {
            self.out.push((i, parts));
        }
    }

    fn step(&mut self, i: usize) {
        let b = self.b;
        match b.tags[i] {
            Tag::Read => {
                let p = b.decode_place(b.data[i][0]);
                if let Some(PlaceRoot::Local(l)) = p.as_ref().map(|p| p.root) {
                    self.stamp[i] = self.stores[l.idx()];
                }
                if b.local_read(i).is_none()
                    && (self.copyable)(b.ty[i])
                    && let Some(key) = p.and_then(|p| self.key(&p, i))
                {
                    let (g, at) = (self.g, u32_of(i));
                    self.read[i] = Some(Src { key, g, at });
                }
            }
            Tag::Store => {
                let (word, v) = (b.data[i][0], b.data[i][1]);
                if word & place::BARE_LOCAL != 0 {
                    let l = LocalId::from_raw(word & !place::BARE_LOCAL);
                    self.stores[l.idx()] += 1;
                    self.g += u32::from(self.pinned[l.idx()]);
                    self.copies[l.idx()] = self.copy_of(v, i).filter(|_| !self.pinned[l.idx()]);
                    return;
                }
                let Some(p) = b.decode_place(word) else {
                    return self.g += 1;
                };
                if let Some(k) = self.key(&p, i)
                    && !matches!(p.root, PlaceRoot::Local(l) if self.copies[l.idx()].is_some())
                {
                    self.narrow(i, &k, v);
                }
                if let PlaceRoot::Local(l) = p.root {
                    let ty = match value(v, self.n) {
                        Some(x) => Some(b.ty[x]),
                        None => b.consts.get((v & !Ref::CONST_BIT) as usize).map(|c| c.0),
                    };
                    self.local_write(l, &p.proj, ty);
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
            Tag::Intrinsic => {
                use IntrinsicOp::{Empty, Item, MapSet};
                let op = IntrinsicOp::from_u32(b.data[i][0]);
                if op == Some(MapSet)
                    && let [m, k, v] = *b.record(b.data[i][1])
                    && let Some(id) = self.entry(m, k, i)
                    && let Some(s) = value(m, self.n).and_then(|x| self.read[x].clone())
                {
                    let mut key = s.key;
                    key.extend([12, K_ENTRY, id]);
                    self.narrow(i, &key, v);
                }
                // A change of a collection in a local's part, made unique
                // first, writes no place another sees.
                // An `@intrinsic` std function may write anything; the others
                // only read.
                match hd_tir::own::changed(b, i).next() {
                    Some((_, w)) if local_path(b, w).is_some() => self.touch(w),
                    None if !matches!(op, None | Some(Item | Empty)) => {}
                    _ => self.opaque(i),
                }
            }
            t if pure(t) => {}
            Tag::Scope if b.record(b.data[i][1]).is_empty() => {}
            _ => self.opaque(i),
        }
    }

    /// What a store of `v` at `at` into a local makes it a copy of.
    fn copy_of(&self, v: u32, at: usize) -> Option<Copy> {
        let x = value(v, self.n)?;
        if let Some(d) = self.b.local_read(x) {
            let c = self.copies[d.idx()].clone()?;
            let ok = self.stamp[x] == self.stores[d.idx()]
                && self.nest.dominates(self.topo, c.at, u32_of(x));
            return ok.then_some(Copy {
                at: u32_of(at),
                ..c
            });
        }
        Some(Copy {
            src: self.read[x].clone()?,
            at: u32_of(at),
            changed: Vec::new(),
            whole: false,
        })
    }
}

/// Runs the pass over `b`; whether it changed anything.
///
/// # Errors
/// A malformed body the splice cannot renumber.
pub fn run(b: &mut Body, copies: &dyn Fn(Ty) -> bool) -> Result<bool, String> {
    let n = b.len();
    let locals = b.local_ty.len();
    let narrows = |i: usize| {
        (b.tags[i] == Tag::Store && b.data[i][0] & place::BARE_LOCAL == 0)
            || (b.tags[i] == Tag::Intrinsic
                && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::MapSet))
    };
    if !(0..n).any(narrows) {
        return Ok(false);
    }
    let mut pinned = vec![false; locals];
    for c in &b.cap_local {
        pinned[c.idx()] = true;
    }
    for i in (0..n).filter(|&i| b.tags[i] == Tag::Ref) {
        if let Some(p) = b.decode_place(b.data[i][0])
            && let PlaceRoot::Local(l) = p.root
        {
            pinned[l.idx()] = true;
        }
    }
    let topo = Topology::new(b);
    let nest = Nest::new(b, &topo);
    // ruled out: an instruction under no root, which the verifier rejects;
    // the walk would miss its writes, so such a body is left alone.
    if nest.preorder().len() != n {
        return Ok(false);
    }
    let mut w = Walk {
        b,
        topo: &topo,
        nest: &nest,
        copyable: copies,
        n,
        g: 0,
        stores: vec![0; locals],
        copies: vec![None; locals],
        pinned,
        stamp: vec![NONE; n],
        read: vec![None; n],
        entries: hd_base::HashMap::default(),
        out: Vec::new(),
    };
    // A block a cleanup scope, a provider or a suspension runs may write
    // at its end too (a suite, a disposal): its subtree's end is a write.
    let mut ends: Vec<u32> = Vec::new();
    for (pre, &x) in nest.preorder().iter().enumerate() {
        while ends.last().is_some_and(|&e| (e as usize) < pre) {
            ends.pop();
            w.g += 1;
        }
        let x = x as usize;
        w.step(x);
        let runs_in_place = match b.tags[x] {
            Tag::Scope => b.record(b.data[x][1]).is_empty(),
            t => pure(t),
        };
        if !runs_in_place && nest.exit(u32_of(x)) as usize > pre {
            ends.push(nest.exit(u32_of(x)));
        }
    }
    let out = std::mem::take(&mut w.out);
    if out.is_empty() {
        return Ok(false);
    }
    rewrite(b, &topo, out)
}

/// Replaces each narrowed store by the stores of its parts, and deletes
/// the local reads and structs only it used.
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
    let (mut inserts, mut removed, mut dead) = (Vec::new(), Vec::new(), Vec::new());
    // Each new instruction goes before instruction `at`, with the store's
    // syntax.
    let insert = |inserts: &mut Vec<BatchInsert>, (at, syn): (usize, _), tag, data, ty| {
        inserts.push(BatchInsert {
            block: topo.blk[at],
            pos: topo.pos[at],
            tag,
            data,
            ty,
            syn,
        });
        u32_of(n + inserts.len() - 1)
    };
    for (s, parts) in out {
        let syn = b.syn[s];
        let mut target = b.decode_place(b.data[s][0]);
        let mut stored = b.data[s][1];
        if b.tags[s] == Tag::Intrinsic {
            // A map store at a known entry writes the entry's place, looked
            // up just before, as `m[k].a = x` does.
            let [m, k, v] = *b.record(b.data[s][1]) else {
                continue;
            };
            dead.extend([m, k]);
            stored = v;
            target = value(m, n).and_then(|x| b.decode_place(b.data[x][0]));
            if !parts.is_empty() {
                let ops = b.push_record(&[m, k]);
                let usize_ty = Ty::prim(hd_types::Prim::Usize);
                let e = insert(
                    &mut inserts,
                    (s, syn),
                    Tag::Intrinsic,
                    [IntrinsicOp::MapEntry as u32, ops],
                    usize_ty,
                );
                for x in [m, k].into_iter().filter_map(|x| value(x, n)) {
                    uses[x] += 1;
                }
                if let Some(p) = &mut target {
                    p.proj.push(Proj::Elem(Ref(e)));
                }
            }
        }
        let Some(target) = target else { continue };
        for (path, val) in parts {
            let mut p = target.clone();
            p.proj.extend(path);
            let word = b.push_record(&p.words().ok_or("narrow: a bare target")?);
            let v = match val {
                Val::Value(x) => {
                    if let Some(y) = value(x, n) {
                        uses[y] += 1;
                    }
                    x
                }
                Val::Part(l, q, ty, at) => {
                    let proj = q.iter().map(|&f| Proj::Field(f)).collect();
                    let src = Place {
                        root: PlaceRoot::Local(l),
                        proj,
                    };
                    let from = b.push_record(&src.words().ok_or("narrow: a bare part")?);
                    insert(
                        &mut inserts,
                        (at as usize, syn),
                        Tag::Read,
                        [from, ReadMode::Use as u32],
                        ty,
                    )
                }
            };
            insert(&mut inserts, (s, syn), Tag::Store, [word, v], Ty::VOID);
        }
        removed.push(u32_of(s));
        dead.push(stored);
    }
    let mut gone = vec![false; n];
    for &s in &removed {
        gone[s as usize] = true;
    }
    while let Some(w) = dead.pop() {
        let Some(x) = value(w, n) else { continue };
        uses[x] -= 1;
        let pure = b.tags[x] == Tag::NewStruct || local_path(b, w).is_some();
        if uses[x] == 0 && !gone[x] && pure {
            gone[x] = true;
            removed.push(u32_of(x));
            if b.tags[x] == Tag::NewStruct {
                dead.extend_from_slice(b.record(b.data[x][1]));
            }
        }
    }
    hd_tir::own::edit_batch(b, topo, &inserts, &removed)?;
    Ok(true)
}

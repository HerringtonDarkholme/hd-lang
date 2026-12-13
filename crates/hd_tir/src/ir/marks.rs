//! The checker's read marks (#3095, invariant 26): the checker writes
//! `copy`, `move` or `borrow` on each read, MIR's `Copy` and `Move`
//! operands and its place uses, and [`verify_marks`] holds a body to them:
//!
//! 1. a `copy` read's type copies;
//! 2. no read, reference or store into a part of a place follows a `move`
//!    of it on some path, until a `Store` refills it (`ref.move`);
//! 3. no use of a `borrow` read's value follows, on some path, a `move`
//!    of its place or a `Store` into it: the place stays unmoved and
//!    unchanged while the value lives.
//!
//! A place is a local and its leading field and variant steps; one behind
//! a dereference or rooted at a pointer is not moved out of, so it is no
//! move path. One forward walk per sub-body over the structured control
//! flow (`own::flow`), one bit per move path and one per `borrow` read:
//! O(instructions × bits / 64) a body. `use` reads, which bodies the
//! checker did not write keep, are reads with no mark to check.
//!
//! Until the ownership passes keep the marks (#3095 phase 2), the driver
//! gives them every read as `use` ([`unmark_reads`]).

use hd_base::SliceSort as _;
use hd_base::{HashMap, LocalId};
use hd_types::Ty;

use super::{Body, CaptureMode, NONE, PlaceRoot, Proj, ReadMode, Tag, Topology, VerifyError};
use crate::own::flow::{BitArena, Flow, Forward, Suites, forward};
use crate::own::{Operand, operands};

/// The invariant [`verify_marks`] reports.
pub const MARKS_INVARIANT: u8 = 26;

/// A variant step in a path, beside its index.
const VARIANT: u32 = 1 << 31;

/// Gives every `copy` read mode `use` and keeps each `move` and `borrow`:
/// the ownership passes keep the checker's moves and borrows and still
/// infer copies (#3095 phase 2).
pub fn unmark_reads(b: &mut Body) {
    for i in 0..b.len() {
        if b.tags[i] == Tag::Read && b.data[i][1] == ReadMode::Copy as u32 {
            b.data[i][1] = ReadMode::Use as u32;
        }
    }
}

/// The local and field path a place names, and whether the place is that
/// path itself rather than behind a dereference in it.
#[derive(Clone)]
struct Access {
    local: LocalId,
    path: Vec<u32>,
    exact: bool,
}

fn access(b: &Body, i: usize, acc: &[Option<Access>]) -> Option<Access> {
    if !matches!(b.tags[i], Tag::Read | Tag::Ref | Tag::Store) {
        return None;
    }
    let p = b.decode_place(b.data[i][0])?;
    let (local, mut path) = match p.root {
        PlaceRoot::Local(l) => (l, Vec::new()),
        // A place rooted at an exact read of a local's path is that path's.
        PlaceRoot::Value(r) => match r.as_inst().and_then(|v| acc.get(v.0 as usize)) {
            Some(Some(a)) if a.exact && b.tags[r.0 as usize] == Tag::Read => {
                (a.local, a.path.clone())
            }
            _ => return None,
        },
        _ => return None,
    };
    let mut exact = true;
    for step in &p.proj {
        match *step {
            Proj::Field(k) => path.push(k),
            Proj::Variant(k) => path.push(k | VARIANT),
            Proj::Deref => {
                exact = false;
                break;
            }
        }
    }
    Some(Access { local, path, exact })
}

fn overlaps(a: &[u32], c: &[u32]) -> bool {
    a.starts_with(c) || c.starts_with(a)
}

/// Verifies the checker's marks on `b` (invariants 26, [the module](self));
/// `copies` answers whether a value of a type copies.
pub fn verify_marks(b: &Body, copies: &mut dyn FnMut(Ty) -> bool) -> Vec<VerifyError> {
    let mut errs = Vec::new();
    let n = b.len();
    let mode = |i: usize| ReadMode::from_u32(b.data[i][1]);
    let mut last = (Ty::VOID, true);
    for i in 0..n {
        if b.tags[i] == Tag::Read && mode(i) == Some(ReadMode::Copy) {
            if last.0 != b.ty[i] {
                last = (b.ty[i], copies(b.ty[i]));
            }
            if !last.1 {
                errs.push(VerifyError {
                    invariant: MARKS_INVARIANT,
                    inst: super::u32_of(i),
                    what: "a `copy` read of a type that does not copy".into(),
                });
            }
        }
    }
    let mut acc: Vec<Option<Access>> = Vec::with_capacity(n);
    for i in 0..n {
        let a = access(b, i, &acc);
        acc.push(a);
    }
    // A read whose every use is a place rooted at it is no use of its own;
    // the uses at the ends of its chain are.
    let mut ops = Vec::new();
    let mut link = vec![false; n];
    let mut used = vec![false; n];
    let mut rooted = vec![true; n];
    // A copy update takes from its base only the fields its record does
    // not replace (`expr.update.copy-time`): the fields every use of a
    // read replaces, when each use is such a base.
    let mut replaced: Vec<Option<Vec<u32>>> = vec![None; n];
    let mut base_only = vec![true; n];
    for i in 0..n {
        operands(b, i, &mut ops);
        let update_base = (b.tags[i] == Tag::CopyStruct)
            .then(|| super::Ref(b.data[i][0]).as_inst().map(|v| v.0))
            .flatten();
        let root = (matches!(b.tags[i], Tag::Read | Tag::Ref | Tag::Store))
            .then(|| b.decode_place(b.data[i][0]))
            .flatten()
            .and_then(|p| match p.root {
                PlaceRoot::Value(r) => r.as_inst().map(|v| v.0),
                _ => None,
            });
        for op in &ops {
            let v = op.value as usize;
            used[v] = true;
            if root != Some(op.value) {
                rooted[v] = false;
            }
            // A place rooted at the read is a use of that part alone.
            if update_base == Some(op.value) {
                let fields = b
                    .record(b.data[i][1])
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| p[0]);
                let fields: Vec<u32> = match replaced[v].take() {
                    None => fields.collect(),
                    Some(had) => fields.filter(|f| had.contains(f)).collect(),
                };
                replaced[v] = Some(fields);
            } else if root != Some(op.value) {
                base_only[v] = false;
            }
        }
    }
    for i in 0..n {
        link[i] = b.tags[i] == Tag::Read && acc[i].is_some() && used[i] && rooted[i];
    }
    // The move paths, then the borrows, each a bit.
    let mut paths: Vec<(LocalId, Vec<u32>)> = Vec::new();
    let mut path_of: HashMap<(LocalId, Vec<u32>), u32> = HashMap::default();
    let mut move_bit = vec![NONE; n];
    let mut borrow_bit = vec![NONE; n];
    let mut borrows: Vec<(LocalId, Vec<u32>)> = Vec::new();
    let mut kept_out: Vec<Vec<u32>> = Vec::new();
    let mut bit = |paths: &mut Vec<(LocalId, Vec<u32>)>, key: (LocalId, Vec<u32>)| {
        *path_of.entry(key).or_insert_with_key(|key| {
            paths.push(key.clone());
            super::u32_of(paths.len() - 1)
        })
    };
    let mut closure_moves: HashMap<u32, Vec<u32>> = HashMap::default();
    for i in 0..n {
        match b.tags[i] {
            Tag::Read if !link[i] => {
                let Some(a) = acc[i].as_ref().filter(|a| a.exact) else {
                    continue;
                };
                match mode(i) {
                    Some(ReadMode::Move) => {
                        move_bit[i] = bit(&mut paths, (a.local, a.path.clone()));
                    }
                    Some(ReadMode::Borrow) => {
                        borrow_bit[i] = super::u32_of(borrows.len());
                        borrows.push((a.local, a.path.clone()));
                        let left = replaced[i].take().filter(|_| base_only[i]);
                        kept_out.push(left.unwrap_or_default());
                    }
                    _ => {}
                }
            }
            Tag::Closure if !b.is_instantiation(i) => {
                if let [start, len, ..] = *b.record(b.data[i][1]) {
                    for c in start..start.saturating_add(len) {
                        let (Some(&l), Some(CaptureMode::Move)) =
                            (b.cap_local.get(c as usize), b.cap_mode.get(c as usize))
                        else {
                            continue;
                        };
                        let k = bit(&mut paths, (l, Vec::new()));
                        closure_moves.entry(super::u32_of(i)).or_default().push(k);
                    }
                }
            }
            _ => {}
        }
    }
    if paths.is_empty() && borrows.is_empty() {
        return errs;
    }
    let base = super::u32_of(paths.len());
    let mut of_local: HashMap<LocalId, (Vec<u32>, Vec<u32>)> = HashMap::default();
    for (k, (l, _)) in paths.iter().enumerate() {
        of_local.entry(*l).or_default().0.push(super::u32_of(k));
    }
    for (k, (l, _)) in borrows.iter().enumerate() {
        of_local
            .entry(*l)
            .or_default()
            .1
            .push(base + super::u32_of(k));
    }
    let topo = Topology::new(b);
    let mut flow = Flow::default();
    flow.arena.words = (paths.len() + borrows.len()).div_ceil(64);
    let mut walk = Walk {
        acc: &acc,
        link: &link,
        move_bit: &move_bit,
        borrow_bit: &borrow_bit,
        base,
        paths: &paths,
        borrows: &borrows,
        kept_out: &kept_out,
        of_local: &of_local,
        closure_moves: &closure_moves,
        ops: Vec::new(),
        found: HashMap::default(),
    };
    for &root in &b.sub_root {
        if (root as usize) < n && b.tags[root as usize] == Tag::Block {
            let st = flow.arena.alloc(None);
            forward(b, &topo, &mut flow, &mut walk, root, st);
            flow.arena.free(st);
        }
    }
    let mut found: Vec<(u32, String)> = walk.found.into_values().collect();
    found.sort_stable_by_key(|f| f.0);
    errs.extend(found.into_iter().map(|(inst, what)| VerifyError {
        invariant: MARKS_INVARIANT,
        inst,
        what,
    }));
    errs
}

/// The mark walk's transfer: a move path's bit is set while the path may
/// have moved, a borrow's while its place may have changed since the read.
struct Walk<'x> {
    acc: &'x [Option<Access>],
    link: &'x [bool],
    move_bit: &'x [u32],
    borrow_bit: &'x [u32],
    /// The first borrow bit, past the move paths'.
    base: u32,
    paths: &'x [(LocalId, Vec<u32>)],
    borrows: &'x [(LocalId, Vec<u32>)],
    /// Per borrow, the fields of its place its uses do not take: a copy
    /// update's replaced fields.
    kept_out: &'x [Vec<u32>],
    /// Each local's move path bits and borrow bits.
    of_local: &'x HashMap<LocalId, (Vec<u32>, Vec<u32>)>,
    closure_moves: &'x HashMap<u32, Vec<u32>>,
    ops: Vec<Operand>,
    /// The first finding per local, by instruction.
    found: HashMap<LocalId, (u32, String)>,
}

impl Walk<'_> {
    fn find(&mut self, l: LocalId, x: u32, what: String) {
        let at = self.found.entry(l).or_insert((x, what.clone()));
        if x < at.0 {
            *at = (x, what);
        }
    }

    /// A use of `path` of `l` after a move of a path that holds it or lies
    /// in it; with `strict`, one that holds it, as a `Store` into a part
    /// of a moved value is.
    fn use_of(&mut self, l: LocalId, path: &[u32], strict: bool, x: u32, s: &BitArena, st: usize) {
        let Some((moves, _)) = self.of_local.get(&l) else {
            return;
        };
        for &k in moves {
            let p = &self.paths[k as usize].1;
            let hit = if strict {
                p.len() < path.len() && path.starts_with(p)
            } else {
                overlaps(p, path)
            };
            if hit && s.get(st, k) {
                self.find(
                    l,
                    x,
                    format!("a use of `${}` after a `move` of it", l.raw()),
                );
                return;
            }
        }
    }

    /// A `move` of or a `Store` into `path` of `l` changes the place of
    /// each borrow that overlaps it, but for borrow bit `through`'s: a part
    /// moved out through the borrowed value itself, as a struct update
    /// takes its fields from its base (`Request { ...r, body }`), leaves
    /// that value's other parts for its later uses; so does a change of a
    /// field a copy update replaces, which it never takes from its base.
    fn change(&self, l: LocalId, path: &[u32], through: u32, s: &mut BitArena, st: usize) {
        let Some((_, borrows)) = self.of_local.get(&l) else {
            return;
        };
        for &k in borrows {
            let at = (k - self.base) as usize;
            let place = &self.borrows[at].1;
            let untaken = path.len() > place.len()
                && path.starts_with(place)
                && self.kept_out[at].contains(&path[place.len()]);
            if k != through && !untaken && overlaps(place, path) {
                s.set(st, k, true);
            }
        }
    }

    /// The operands of `x` that are `borrow` reads, each a use of its
    /// value: its place must not have changed since the read.
    fn operands(&mut self, b: &Body, x: u32, s: &BitArena, st: usize) {
        let mut ops = std::mem::take(&mut self.ops);
        operands(b, x as usize, &mut ops);
        for op in &ops {
            let k = self
                .borrow_bit
                .get(op.value as usize)
                .copied()
                .unwrap_or(NONE);
            if k != NONE && s.get(st, self.base + k) {
                let l = self.borrows[k as usize].0;
                self.find(
                    l,
                    x,
                    format!(
                        "a use of `borrow` read %{} after its place `${}` changed",
                        op.value,
                        l.raw()
                    ),
                );
            }
        }
        self.ops = ops;
    }
}

impl Forward for Walk<'_> {
    const SUITES: Suites = Suites::FromExits;

    fn stmt(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        let i = x as usize;
        self.operands(b, x, s, st);
        match b.tags[i] {
            tag @ (Tag::Read | Tag::Ref | Tag::Store) => {
                let Some(a) = self.acc[i].clone() else {
                    return;
                };
                if self.link[i] {
                    return;
                }
                if tag == Tag::Store && a.exact {
                    self.use_of(a.local, &a.path, true, x, s, st);
                    self.change(a.local, &a.path, NONE, s, st);
                    if let Some((moves, _)) = self.of_local.get(&a.local) {
                        for &k in moves {
                            if self.paths[k as usize].1.starts_with(&a.path) {
                                s.set(st, k, false);
                            }
                        }
                    }
                    return;
                }
                self.use_of(a.local, &a.path, false, x, s, st);
                if self.move_bit[i] != NONE {
                    let through = match b.decode_place(b.data[i][0]).map(|p| p.root) {
                        Some(PlaceRoot::Value(r)) => match self.borrow_bit.get(r.0 as usize) {
                            Some(&k) if k != NONE => self.base + k,
                            _ => NONE,
                        },
                        _ => NONE,
                    };
                    self.change(a.local, &a.path, through, s, st);
                    s.set(st, self.move_bit[i], true);
                }
                if self.borrow_bit[i] != NONE {
                    s.set(st, self.base + self.borrow_bit[i], false);
                }
            }
            Tag::Closure if !b.is_instantiation(i) => {
                if let [start, len, ..] = *b.record(b.data[i][1]) {
                    for c in start..start.saturating_add(len) {
                        if let Some(&l) = b.cap_local.get(c as usize) {
                            self.use_of(l, &[], false, x, s, st);
                        }
                    }
                }
                for &k in self.closure_moves.get(&x).into_iter().flatten() {
                    let l = self.paths[k as usize].0;
                    self.change(l, &[], NONE, s, st);
                    s.set(st, k, true);
                }
            }
            _ => {}
        }
    }

    fn enter(&mut self, b: &Body, x: u32, s: &mut BitArena, st: usize) {
        self.operands(b, x, s, st);
    }
}

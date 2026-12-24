//! The exit set and drop elaboration as statements (steps 7c and 7d1 of
//! the backend-neutral TIR record (git history at 1586da9d4)), after the passes' verifier,
//! as rustc elaborates drops after borrow checking. Each release of a
//! place goes under the drop flags ([`super::drop_flags`]) its drops read:
//! the place's own flag guards it all; with flags under it, it drops whole
//! when they all hold, else each part the same way (rustc's open drop), so
//! the hook of a partly moved value never runs. A `Drop` of a variant's
//! field drops only while the enum holds that variant. A parameter with no
//! flag releases under whether the instance owns it
//! ([`IntrinsicOp::ParamOwned`]), which its flag starts as otherwise. The
//! releases: a `Drop`, a cancel block's `Release` of a value, what a
//! `Store` overwrites, and the exit set ([`Body::exit_drops`], then the
//! parameters' exit counts) at a root's end, inline, and for each
//! `return` and cancel exit in the sub-body's exit chain
//! ([`Body::exit_tree`]); a value a `return` does not consume takes the
//! caller's count first, a stated `Retain`, where it stands.
//!
//! The exit chain is rustc's `DropTree` (`rustc_mir_build/src/builder/
//! scope.rs`: nodes of (drop, next), each made once, and entry points
//! that branch in) for the exit set. A node releases one member; the
//! members run youngest first, by where the body first names each in the
//! order a backend emits it (a point's cancel block at the point; a
//! parameter or capture from the start). A way out enters at the youngest
//! member named before it, and falls through the older ones: a member
//! named only after it is bound in a scope its path has not entered, or
//! re-entered after its drop, so it holds nothing there (names.definite),
//! and no way out reads a local it could not have written. A member
//! known-null finds empty at a way out ([`Body::exit_empty`]) is not on
//! its path at all, neither released nor tested: as rustc's drop
//! elaboration, a drop dead on a path gets its own way in past it, and
//! nodes are keyed by (member, next) as rustc's `DropNodeKey`, so ways in
//! that skip the same members share them. So the exit set's code is
//! O(distinct paths' nodes) per sub-body, O(members) for straight-line
//! code, not O(ways out x members), and the root's end, the normal path,
//! keeps its copy where it stands, less what is empty there. A sub-body
//! with one way out that releases anything shares nothing: that way out
//! writes the exit set where it stands, less what is empty there.
//! A cell keeps its flags in its layout. A flag no release reads, as of a
//! root moved before every way out, goes with the statements that write
//! it ([`unread_flags`]).
//!
//! Cost: one walk and a consumer census, O(N), then per release O(the
//! flags at and under its place and the fields on their paths), the
//! output's size; the chains O(ways in + known-empty rows + nodes)
//! (`Chains::enter`); one scan for unread flags; one renumbering.

use hd_base::{HashMap, NodeIdx, SliceSort as _};
use hd_types::Ty;

use super::OwnCx;
use super::drop_flags::{Key, cells, key_of, read, step_words, word_of};
use super::reason::{CANCELLED, EXIT_DROP, OVERWRITTEN};
use crate::ir::count::{At, Info, Part};
use crate::ir::{
    Body, IntrinsicOp, NONE, Op, PrimOp, ReadMode, Ref, Root, Tag, Topology, for_blocks,
};
use crate::ir::{local_flags, place, return_word, u32_of};

/// A root's flagged paths, as step words and flag local, sorted so the
/// paths under a path follow it.
type Paths = Vec<(Vec<u32>, u32)>;

/// The parts of a type the open drop descends into ([`OwnCx::drop_parts`]).
pub type Parts<'a> = dyn Fn(Ty, Option<u32>, &mut Vec<Ty>) -> bool + 'a;

/// The rows being written, and the release being written: its root, its
/// flags, its `Drop`s' reason and source position.
struct Elab<'a> {
    b: &'a mut Body,
    /// The parts drop elaboration opens ([`OwnCx::drop_parts`]).
    parts: &'a Parts<'a>,
    /// Whether a cell's node of a type has drop slots under it
    /// ([`OwnCx::counted`]): one with no counted or local reference and
    /// no hook is one slot, as `hd_wasm`'s cell layout lays it out.
    opens: &'a dyn Fn(Ty) -> bool,
    flags: HashMap<Key, Paths>,
    /// Per local, whether it lives in a cell (`drop_flags::cells`).
    cells: Vec<bool>,
    out: Vec<u32>,
    key: Key,
    paths: Paths,
    reason: u32,
    syn: NodeIdx,
    /// Per local, the sub-body it is a parameter of whose ownership the
    /// link decides, else `NONE`, and the sub-body of the release being
    /// written.
    param_of: Vec<u32>,
    sub: u32,
}

impl Elab<'_> {
    fn row(&mut self, tag: Tag, data: [u32; 2], ty: Ty) -> u32 {
        let b = &mut *self.b;
        b.tags.push(tag);
        b.data.push(data);
        b.ty.push(ty);
        b.syn.push(self.syn);
        if !b.anchors.is_empty() {
            b.anchors.push(NONE);
        }
        u32_of(b.len() - 1)
    }

    /// Reads flag local `flag`; `NONE`: whether the instance owns the
    /// parameter that is the root.
    fn read(&mut self, flag: u32) -> u32 {
        let (Key::Local(l), NONE) = (self.key, flag) else {
            let data = [place::BARE_LOCAL | flag, ReadMode::Copy as u32];
            return self.row(Tag::Read, data, Ty::BOOL);
        };
        self.b.consts.push((Ty::I32, u64::from(l)));
        let k = Ref::konst(u32_of(self.b.consts.len() - 1)).0;
        let args = self.b.push_record(&[k]);
        self.row(
            Tag::Intrinsic,
            [IntrinsicOp::ParamOwned as u32, args],
            Ty::BOOL,
        )
    }

    /// `If cond [arms]`, an arm `None` for none.
    fn when(&mut self, cond: u32, arms: [Option<Vec<u32>>; 2]) -> u32 {
        let arms = arms.map(|arm| {
            let list = arm.map(|list| self.b.push_record(&list));
            list.map_or(NONE, |list| self.row(Tag::Block, [list, NONE], Ty::VOID))
        });
        let arms = self.b.push_record(&arms);
        self.row(Tag::If, [cond, arms], Ty::VOID)
    }

    /// The open drop of the place at `steps`, of type `ty`, in evaluation
    /// order: each read before what it guards.
    fn open(&mut self, steps: &mut Vec<u32>, ty: Ty) -> Result<Vec<u32>, String> {
        // The paths at and under `steps` are one sorted range: one search.
        let at = self.paths.partition_point(|p| p.0 < *steps);
        let own = self.paths.get(at).filter(|p| p.0 == *steps).map(|p| p.1);
        let below: Vec<u32> = (self.paths[at + usize::from(own.is_some())..].iter())
            .take_while(|p| p.0.starts_with(steps))
            .map(|p| p.1)
            .collect();
        let own = own.map(|f| self.read(f));
        let word = word_of(self.b, self.key, steps);
        let leaf = self.row(Tag::Drop, [word, self.reason], Ty::VOID);
        let mut list = vec![leaf];
        if let Some((&first, rest)) = below.split_first() {
            let mut all = self.read(first);
            list = vec![all];
            for &f in rest {
                let r = self.read(f);
                let args = self.b.push_record(&[all, r]);
                all = self.row(Tag::Prim, [PrimOp::And as u32, args], Ty::BOOL);
                list.extend([r, all]);
            }
            // ruled out: the checker moves a part only out of a value laid
            // out in place, whose parts `OwnCx::drop_parts` names.
            let parts = Some(self.below(steps, ty, false)?).filter(|p| !p.is_empty());
            let parts =
                parts.ok_or_else(|| format!("a drop flag under {ty:?}, which does not open"))?;
            list.push(self.when(all, [Some(vec![leaf]), Some(parts)]));
        }
        Ok(match own {
            Some(c) => vec![c, self.when(c, [Some(list), None])],
            None => list,
        })
    }

    /// The parts the open drop descends into, as their steps and type: a
    /// struct's or tuple's fields, or each variant's payload fields.
    fn children(&self, ty: Ty) -> Vec<(Vec<u32>, Ty)> {
        let (mut fields, mut out) = (Vec::new(), Vec::new());
        if (self.parts)(ty, None, &mut fields) {
            out.extend(
                (0u32..)
                    .zip(fields)
                    .map(|(f, t)| (vec![place::PROJ_FIELD | f], t)),
            );
            return out;
        }
        for v in 0u32.. {
            if !(self.parts)(ty, Some(v), &mut fields) {
                break;
            }
            let variant = |(f, t)| (vec![place::PROJ_VARIANT | v, place::PROJ_FIELD | f], t);
            out.extend((0u32..).zip(fields.drain(..)).map(variant));
        }
        out
    }

    /// The open drops of the parts of the place at `steps` (`cell`: in a
    /// cell's slots, else under the flags).
    fn below(&mut self, steps: &mut Vec<u32>, ty: Ty, cell: bool) -> Result<Vec<u32>, String> {
        let mut out = Vec::new();
        for (step, t) in self.children(ty) {
            let n = steps.len();
            steps.extend(step);
            out.extend(if cell {
                self.cell(steps, t)?
            } else {
                self.open(steps, t)?
            });
            steps.truncate(n);
        }
        Ok(out)
    }

    /// Releases place `word` under its flags: a parameter's (`param`), with
    /// none, under whether the instance owns it.
    fn release(&mut self, word: u32, reason: u32, param: bool) -> Result<(), String> {
        self.key = key_of(self.b, word).ok_or("a release of a place in no local or value")?;
        self.reason = reason;
        let owned = param.then(|| (Vec::new(), NONE));
        self.paths = self
            .flags
            .get(&self.key)
            .cloned()
            .unwrap_or_else(|| owned.into_iter().collect());
        let mut steps = step_words(self.b, word).to_vec();
        let mut ty = match self.key {
            Key::Local(l) => self.b.local_ty[l as usize],
            Key::Value(v) => self.b.ty[v as usize],
        };
        let (mut variant, mut parts) = (None, Vec::new());
        for &s in &steps {
            if s & place::PROJ_KIND == place::PROJ_VARIANT {
                variant = Some(s & place::PROJ_INDEX);
            } else if (self.parts)(ty, variant.take(), &mut parts) {
                ty = parts[(s & place::PROJ_INDEX) as usize];
            }
        }
        // A parameter's release runs only where the instance owns it: a
        // lent one's flags are never read (its own flag starts false).
        let lent = matches!(self.key, Key::Local(l) if self.param_of[l as usize] == self.sub);
        let owned = (lent && self.paths.iter().all(|p| p.1 != NONE)).then(|| self.read(NONE));
        // What a store overwrites in a cell with drop slots: its slots say
        // what is whole, under a slot's whole flag.
        let rows = match self.key {
            Key::Local(l) if reason == OVERWRITTEN && self.cells[l as usize] => {
                let own = self.paths.first().map(|p| p.1);
                let own = own.map(|f| self.read(f));
                let list = self.cell(&mut steps, ty)?;
                match own {
                    Some(c) => vec![c, self.when(c, [Some(list), None])],
                    None => list,
                }
            }
            _ => self.open(&mut steps, ty)?,
        };
        match owned {
            Some(c) => {
                let guarded = self.when(c, [Some(rows), None]);
                self.out.extend([c, guarded]);
            }
            None => self.out.extend(rows),
        }
        Ok(())
    }

    /// The release of exit-set member `(word, count)`: the place under its
    /// flags, then a parameter's exit count.
    fn member(&mut self, (word, count): (u32, u32)) -> Result<(), String> {
        self.release(word, EXIT_DROP, count != NONE)?;
        if count != NONE {
            let data = self.b.data[count as usize];
            let count = self.row(Tag::Release, data, Ty::VOID);
            self.out.push(count);
        }
        Ok(())
    }

    /// The open drop of the place at `steps`, of type `ty`, in a cell or
    /// in the memory a `Deref` at its start reaches, whose drop slots say,
    /// per node, whether it and all under it are whole
    /// ([`IntrinsicOp::CellFlag`]).
    fn cell(&mut self, steps: &mut Vec<u32>, ty: Ty) -> Result<Vec<u32>, String> {
        let word = word_of(self.b, self.key, steps);
        self.b.consts.push((Ty::I32, u64::from(word)));
        let args = self
            .b
            .push_record(&[Ref::konst(u32_of(self.b.consts.len() - 1)).0]);
        let c = self.row(
            Tag::Intrinsic,
            [IntrinsicOp::CellFlag as u32, args],
            Ty::BOOL,
        );
        let leaf = self.row(Tag::Drop, [word, self.reason], Ty::VOID);
        let parts = if (self.opens)(ty) {
            Some(self.below(steps, ty, true)?).filter(|p| !p.is_empty())
        } else {
            None
        };
        Ok(vec![c, self.when(c, [Some(vec![leaf]), parts])])
    }

    /// Whether place `word` lies in a cell with drop slots.
    fn slotted(&self, word: u32) -> bool {
        matches!(key_of(self.b, word), Some(Key::Local(l)) if self.cells[l as usize])
    }

    /// Whether a flag stands at or under place `word`.
    fn flagged(&self, word: u32) -> bool {
        let paths = key_of(self.b, word).and_then(|k| self.flags.get(&k));
        let steps = step_words(self.b, word);
        paths.is_some_and(|p| p.iter().any(|q| q.0.starts_with(steps)))
    }
}

/// Each sub-body's exit chain (module doc), made as its ways out ask.
struct Chains {
    /// The body's rows before elaboration.
    n: usize,
    /// Per row, its place in the order a backend emits it, from 1;
    /// `NONE` for a row no sub-body's root reaches.
    ord: Vec<u32>,
    /// Per sub-body, its exit-set members the body names, as (where it
    /// first names one, its index in the exit set), sorted: oldest first.
    members: Vec<Vec<(u32, u32)>>,
    /// Per local, its member's place in its sub-body's `members`: the
    /// release of its place, not a parameter's exit count.
    slot: Vec<u32>,
    /// Per sub-body, each node made so far: its block and the node it
    /// runs next, an earlier one, or `NONE` for the way out.
    nodes: Vec<Vec<(u32, u32)>>,
    /// Each run made so far, keyed by (sub-body, the node it runs after
    /// its oldest member, that member): the nodes of consecutive members
    /// from that one up, oldest first.
    runs: HashMap<(u32, u32, u32), Vec<u32>>,
    /// Per sub-body, whether two of its ways out release a member, so
    /// share a node; a lone one writes the exit set in place.
    shared: Vec<bool>,
    /// Each way out that enters a chain: (`Return`, sub-body, node).
    exits: Vec<(u32, u32, u32)>,
}

impl Chains {
    /// One walk of each sub-body in emission order: a block's statements
    /// in order, then each one's blocks and, after a point, its cancel
    /// block. A parameter or a capture is named from the start. O(N +
    /// the known-empty rows).
    fn new(b: &Body, exit: &[Vec<(u32, u32)>]) -> Self {
        let n = b.len();
        let (mut ord, mut first) = (vec![NONE; n], vec![NONE; b.local_ty.len()]);
        for &l in &b.cap_local {
            first[l.idx()] = 0;
        }
        for (l, f) in first.iter_mut().enumerate() {
            if b.local_flags[l] & local_flags::PARAM != 0 {
                *f = 0;
            }
        }
        let (mut at, mut stack, mut returns) = (0, Vec::new(), Vec::new());
        for (s, &root) in b
            .sub_root
            .iter()
            .enumerate()
            .filter(|r| (*r.1 as usize) < n)
        {
            stack.push(root);
            while let Some(x) = stack.pop() {
                let i = x as usize;
                if b.tags[i] == Tag::Block {
                    let list = b.record(b.data[i][0]).iter().rev();
                    stack.extend(list.filter(|&&m| b.tags[m as usize] != Tag::Block));
                    continue;
                }
                at += 1;
                ord[i] = at;
                if b.tags[i] == Tag::Return {
                    returns.push((s, x));
                }
                // What may put a count in a local names it: a place
                // rooted at it (a store, or a reference a call writes
                // through), or the box of its cell.
                let ((p, q), [a, w]) = (b.tags[i].operands(), b.data[i]);
                let places = [(p, a), (q, w)].into_iter().filter(|o| o.0 == Op::Place);
                let boxed = (b.tags[i] == Tag::Box).then_some(a);
                for l in places.filter_map(|o| b.view(o.1).local()).chain(boxed) {
                    if let Some(f) = first.get_mut(l as usize).filter(|f| **f == NONE) {
                        *f = at;
                    }
                }
                stack.extend(b.cancel_block(x));
                let from = stack.len();
                for_blocks(b, i, |blk| stack.push(blk));
                stack[from..].reverse();
            }
        }
        let members: Vec<Vec<(u32, u32)>> = (exit.iter())
            .map(|set| {
                let mut named: Vec<(u32, u32)> = (0u32..)
                    .zip(set)
                    .map(|(k, &(word, _))| (first[(word & !place::BARE_LOCAL) as usize], k))
                    .filter(|m| m.0 != NONE)
                    .collect();
                named.sort_stable();
                named
            })
            .collect();
        let mut slot = vec![NONE; b.local_ty.len()];
        for (set, named) in exit.iter().zip(&members) {
            for (pos, &(_, k)) in (0u32..).zip(named) {
                if let (word, NONE) = set[k as usize] {
                    slot[(word & !place::BARE_LOCAL) as usize] = pos;
                }
            }
        }
        let mut chains = Self {
            n,
            ord,
            members,
            slot,
            nodes: vec![Vec::new(); exit.len()],
            runs: HashMap::default(),
            shared: vec![false; exit.len()],
            exits: Vec::new(),
        };
        // Its ways out that release a member, up to two.
        let mut uses = vec![0u8; exit.len()];
        let mut skip = Vec::new();
        for &(s, x) in &returns {
            let k = chains.prefix(b, s, x, &mut skip);
            if k > skip.len() {
                uses[s] = uses[s].saturating_add(1);
            }
        }
        chains.shared = uses.iter().map(|&u| u > 1).collect();
        chains
    }

    /// How many of sub-body `s`'s members way out `x` may hold: those
    /// named before it. `skip` gets those of them known-null finds empty
    /// there ([`Body::exit_empty`]), ascending. O(log rows + its rows).
    fn prefix(&self, b: &Body, s: usize, x: u32, skip: &mut Vec<u32>) -> usize {
        let at = self.ord[x as usize];
        let k = self.members[s].partition_point(|m| m.0 < at);
        skip.clear();
        skip.extend(
            empty_at(b, x)
                .iter()
                .map(|r| self.slot[r.1.idx()])
                .filter(|&m| (m as usize) < k),
        );
        skip.sort_stable();
        skip.dedup();
        k
    }

    /// Enters way out `x` of sub-body `s`: past the members named after
    /// it, and past each one known empty there, a way in of its own
    /// rather than a test (rustc's drop elaboration: a drop dead on a path
    /// is not on it). The members it releases are runs of consecutive
    /// ones between those it skips; each run, keyed by the node under it
    /// and its oldest member, is made once and grows as a younger way in
    /// asks, so its nodes are shared by every way in that holds the same
    /// members under it. False for a sub-body with no shared node, whose
    /// way out writes the exit set itself.
    ///
    /// cost: O(1 + the members it skips + the nodes it makes), so all ways
    /// in cost O(ways in + known-empty rows + nodes).
    fn enter(
        &mut self,
        e: &mut Elab<'_>,
        exit: &[Vec<(u32, u32)>],
        spans: &mut Vec<(u32, u32, u32)>,
        (s, x): (usize, u32),
        skip: &mut Vec<u32>,
    ) -> Result<bool, String> {
        if !self.shared[s] {
            return Ok(false);
        }
        let k = u32_of(self.prefix(e.b, s, x, skip));
        let root = e.b.sub_root[s] as usize;
        e.syn = e.b.syn.get(root).copied().unwrap_or(NodeIdx::NONE);
        e.sub = u32_of(s);
        let mut under = NONE;
        let mut from = 0;
        for &to in skip.iter().chain(Some(&k)) {
            if to > from {
                let mut run = self
                    .runs
                    .remove(&(u32_of(s), under, from))
                    .unwrap_or_default();
                while u32_of(run.len()) < to - from {
                    let m = self.members[s][from as usize + run.len()].1;
                    let first = spans.last().map_or(u32_of(self.n), |s| s.2);
                    e.member(exit[s][m as usize])?;
                    let list = std::mem::take(&mut e.out);
                    let list = e.b.push_record(&list);
                    let blk = e.row(Tag::Block, [list, NONE], Ty::VOID);
                    spans.push((NONE, first, u32_of(e.b.len())));
                    let next = run.last().copied().unwrap_or(under);
                    run.push(u32_of(self.nodes[s].len()));
                    self.nodes[s].push((blk, next));
                }
                let top = run[(to - from) as usize - 1];
                self.runs.insert((u32_of(s), under, from), run);
                under = top;
            }
            from = to + 1;
        }
        if under != NONE {
            self.exits.push((x, u32_of(s), under));
        }
        Ok(true)
    }

    /// Writes the chains to [`Body::exit_tree`] and [`Body::exits`],
    /// grouped by sub-body.
    fn finish(self, b: &mut Body) {
        let mut base = Vec::with_capacity(self.nodes.len());
        b.exit_tree.clear();
        for (s, nodes) in self.nodes.iter().enumerate() {
            let start = u32_of(b.exit_tree.len());
            base.push(start);
            for &(blk, next) in nodes {
                let next = if next == NONE { NONE } else { start + next };
                b.exit_tree.push([u32_of(s), blk, next]);
            }
        }
        b.exits = (self.exits.iter())
            .map(|&(x, s, k)| (x, base[s as usize] + k))
            .collect();
    }
}

/// Marks `gone` each row of the first `gone.len()` that sets or clears a
/// flag no row of `b` reads, with the `ParamOwned` value a parameter's
/// flag starts from, and their blocks for rebuilding. The flags are made
/// before known-null leaves a member off every way out
/// ([`Body::exit_empty`]), so a moved root may keep a flag no release
/// reads. rustc makes a flag only for a drop that reads it, and sets only
/// paths with one; here a flag goes once every release is written. A
/// cell's rows write its slots, which the backend reads (`owned::lowered`).
/// O(rows) and one bit per local.
fn unread_flags(b: &Body, topo: &Topology, gone: &mut [bool], blocks: &mut Vec<u32>) {
    let mut read = vec![false; b.local_ty.len()];
    for (&tag, &[a, _]) in b.tags.iter().zip(&b.data) {
        if tag == Tag::Read && a & place::BARE_LOCAL != 0 {
            read[(a & !place::BARE_LOCAL) as usize] = true;
        }
    }
    let (cells, _) = cells(b);
    let in_cell = |word: u32| matches!(b.view(word).root, Root::Local(l) if cells[l as usize]);
    for i in 0..gone.len() {
        let [a, w] = b.data[i];
        let (flag, value) = match b.tags[i] {
            Tag::FlagSet | Tag::FlagClear if !in_cell(a) => (w, None),
            Tag::Store if b.param_owned(w).is_some() => (a & !place::BARE_LOCAL, Ref(w).as_inst()),
            _ => continue,
        };
        if read[flag as usize] {
            continue;
        }
        for x in std::iter::once(i).chain(value.map(|v| v.0 as usize)) {
            // A row in no list has nothing to leave.
            if let Some(g) = gone.get_mut(x)
                && topo.blk[x] != NONE
            {
                *g = true;
                blocks.push(topo.blk[x]);
            }
        }
    }
}

/// The rows of [`Body::exit_empty`] for way out `x`: one binary search.
fn empty_at(b: &Body, x: u32) -> &[(u32, hd_base::LocalId)] {
    let rows = &b.exit_empty;
    let from = rows.partition_point(|r| r.0 < x);
    &rows[from..from + rows[from..].partition_point(|r| r.0 == x)]
}

/// Writes `b`'s exit set and elaborates its releases (module doc).
///
/// # Errors
/// A flag under a part that does not open, or a refused renumbering.
pub fn elaborate(b: &mut Body, cx: &dyn OwnCx) -> Result<(), String> {
    super::recorded("own.elaborate", b, cx, |b, cx, _| elaborate_exits(b, cx))
}

fn elaborate_exits(b: &mut Body, cx: &dyn OwnCx) -> Result<(), String> {
    // Each move leaves its place empty, a statement after its counts
    // (`owned::lowered`, L3), but a move out of a value read only by
    // parts, which nothing reads again (`drop_flags::part_read_only`).
    let (topo, mut edits) = (Topology::new(b), super::splice::Tables::default());
    let mut by_parts = Vec::new();
    super::drop_flags::part_read_only(b, &mut by_parts);
    for i in 0..b.len() {
        let read = b.tags[i] == Tag::Read && topo.blk[i] != NONE;
        if read
            && b.data[i][1] == ReadMode::Move as u32
            && key_of(b, b.data[i][0]).is_some()
            && !super::drop_flags::leaves_no_place(b, &by_parts, i)
        {
            let (blk, pos) = super::drop_flags::after(b, &topo, i);
            let args = b.push_record(&[]);
            let data = [IntrinsicOp::Empty as u32, args];
            edits.insert(blk, pos, Tag::Intrinsic, data, Ty::VOID, b.syn[i]);
        }
    }
    super::splice::apply(b, &topo, &mut edits)?;
    let (mut cells, slots) = cells(b);
    let (n, topo) = (b.len(), Topology::new(b));
    let boxed: hd_base::HashSet<u32> = (super::storage::declarations(b, &topo.sub).into_iter())
        .enumerate()
        .filter(|&(l, d)| cells[l] && d != NONE)
        .map(|(_, d)| d)
        .collect();
    let (mut spans, mut gone, mut blocks) = (Vec::new(), vec![false; n], Vec::new());
    let mut put = HashMap::<(u32, bool), Vec<u32>>::default();
    let mut flags = HashMap::<Key, Paths>::default();
    // Each sub-body's exit set: its exit `Drop`s, then its parameters'.
    let mut exit = vec![Vec::new(); b.sub_root.len()];
    for &(s, l) in &b.exit_drops {
        exit[s.idx()].push((place::BARE_LOCAL | l.raw(), NONE));
    }
    for (i, [word, flag]) in b.data.iter().copied().enumerate() {
        let info = Info::read(b, i).filter(|c| c.at == At::Exit && b.tags[i] == Tag::Release);
        if let Some(Part::Local(l)) = info.map(|c| c.part)
            && b.local_flags[l as usize] & local_flags::PARAM != 0
        {
            // Its count moves to each way out (`own::counts::verify`: once on each).
            exit[topo.sub[i] as usize].push((place::BARE_LOCAL | l, u32_of(i)));
            gone[i] = true;
            blocks.push(topo.blk[i]);
        }
        // A parameter's whole flag starts as whether it is owned.
        let (word, flag) = match (b.tags[i], b.param_owned(flag)) {
            (Tag::FlagSet | Tag::FlagClear, _) => (word, flag),
            (Tag::Store, Some(l)) => (place::BARE_LOCAL | l, word & !place::BARE_LOCAL),
            _ => continue,
        };
        // A cell's flags are its slots (the backend's), but a slot's whole
        // flag, which says whether it holds a value.
        let whole = step_words(b, word).is_empty();
        match key_of(b, word).filter(
            |k| !matches!(k, Key::Local(l) if cells[*l as usize] && !(slots[*l as usize] && whole)),
        ) {
            Some(key) if read(b, cx, key) || matches!(key, Key::Local(l) if cells[l as usize]) => {
                let paths = flags.entry(key).or_default();
                paths.push((step_words(b, word).to_vec(), flag));
            }
            // No drop of an instance whose type holds no hook reads a
            // flag: its rows go with the unread ones below.
            _ => {}
        }
    }
    for paths in flags.values_mut() {
        paths.sort_stable();
        paths.dedup_by(|a, b| a.0 == b.0);
    }
    // A cancel block stands in no list: its point's sub-body is its own.
    let mut sub: Vec<usize> = topo.sub.iter().map(|&s| s as usize).collect();
    for &(p, blk) in &b.cancel {
        for &r in b.record(b.data[blk as usize][0]) {
            sub[r as usize] = sub[p as usize];
        }
    }
    let cancel: hd_base::HashSet<u32> = b.cancel.iter().map(|c| c.1).collect();
    let mut consumers = Vec::new();
    super::consumers(b, &topo, cx, &mut consumers);
    let (key, out, paths) = (Key::Value(0), Vec::new(), Vec::new());
    // A cell whose value's drop slots say what is whole.
    for (l, c) in cells.iter_mut().enumerate() {
        *c &= cx.holds_drop(b.local_ty[l]) != super::Tri::No && read(b, cx, Key::Local(u32_of(l)));
    }
    let parts = |t, v, out: &mut Vec<Ty>| cx.drop_parts(t, v, out);
    let opens = |t| cx.counted(t);
    // A parameter with an exit count: its ownership is a link-time fact.
    let mut param_of = vec![NONE; b.local_ty.len()];
    for (s, members) in exit.iter().enumerate() {
        for &(word, _) in members.iter().filter(|m| m.1 != NONE) {
            param_of[(word & !place::BARE_LOCAL) as usize] = u32_of(s);
        }
    }
    let mut e = Elab {
        b,
        parts: &parts,
        opens: &opens,
        flags,
        cells,
        out,
        key,
        paths,
        reason: 0,
        syn: NodeIdx::NONE,
        param_of,
        sub: 0,
    };
    let (mut chains, mut skip) = (Chains::new(e.b, &exit), Vec::new());
    let old = Some(Info::new(At::Operation, Part::Result, OVERWRITTEN));
    for x in 0..n {
        let ([a, w], blk, b) = (e.b.data[x], topo.blk[x], &*e.b);
        let list = |at: u32| b.record(b.data[at as usize][0]);
        let next = (blk != NONE).then(|| list(blk).get(topo.pos[x] as usize + 1));
        let next = next
            .flatten()
            .copied()
            .filter(|&m| Info::read(b, m as usize) == old);
        let ends = |m: Option<&u32>| m.is_none_or(|&m| b.tags[m as usize] != Tag::Return);
        let (site, end) = match b.tags[x] {
            Tag::Drop if e.flagged(a) => ((a, w), false),
            Tag::Release if cancel.contains(&blk) && e.flags.contains_key(&Key::Value(a)) => {
                ((word_of(e.b, Key::Value(a), &[]), CANCELLED), false)
            }
            // A cell's declaration fills the cell its `Box` made, which
            // releases the round before's.
            Tag::Store
                if next.is_some()
                    && (e.flagged(a) || e.slotted(a))
                    && !boxed.contains(&u32_of(x)) =>
            {
                ((a, OVERWRITTEN), false)
            }
            // A return's word: `NONE`, or one of [`return_word`]'s.
            Tag::Return if blk != NONE => ((NONE, w), false),
            // A root's end, unless it leaves by a `return`.
            Tag::Block if topo.is_root[x] && ends(list(u32_of(x)).last()) => ((NONE, NONE), true),
            _ => continue,
        };
        // A way out's chain nodes first: they stand in no list.
        let alone = site.0 == NONE
            && !end
            && !chains.enter(&mut e, &exit, &mut spans, (sub[x], u32_of(x)), &mut skip)?;
        (e.syn, e.sub) = (e.b.syn[x], u32_of(sub[x]));
        if site.0 == NONE {
            let returned =
                !end && Ref(a).as_inst().is_some() && consumers.get(a as usize) != Some(&u32_of(x));
            if returned
                && ![return_word::BORROWED, return_word::CANCELLED].contains(&w)
                && super::tracked(e.b, cx, a as usize)
            {
                let data = [a, Info::new(At::Value, Part::Result, 0).write(e.b)];
                let retain = e.row(Tag::Retain, data, Ty::VOID);
                e.out.push(retain);
            }
            if end || alone {
                // In place, less what known-null finds empty there
                // (`Body::exit_empty`).
                for &(word, count) in &exit[sub[x]] {
                    let l = word & !place::BARE_LOCAL;
                    let empty = empty_at(e.b, u32_of(x)).binary_search_by_key(&l, |r| r.1.raw());
                    if count != NONE || empty.is_err() {
                        e.member((word, count))?;
                    }
                }
            }
        } else {
            // A store stays; the count it released what it overwrote by goes.
            gone[next.map_or(x, |m| m as usize)] = true;
            e.release(site.0, site.1, false)?;
        }
        let first = spans.last().map_or(u32_of(n), |s: &(u32, u32, u32)| s.2);
        spans.push((u32_of(x), first, u32_of(e.b.len())));
        put.insert((u32_of(x), end), std::mem::take(&mut e.out));
        blocks.push(if end { u32_of(x) } else { blk });
    }
    // A suspending sub-body's frame, dropped before its first poll,
    // releases what it holds of the exit set, its parameters and captures:
    // the cancel block of its root (rustc's `coroutine_drop`).
    let caps: hd_base::HashSet<_> = e.b.cap_local.iter().map(|l| l.raw()).collect();
    let mut cold = Vec::new();
    for s in super::cold::sub_bodies(e.b, cx)
        .into_iter()
        .map(|s| s as usize)
    {
        let root = e.b.sub_root[s];
        e.syn = e.b.syn.get(root as usize).copied().unwrap_or(NodeIdx::NONE);
        // A frame holds a count of every parameter (`OwnCx::received`).
        e.sub = NONE;
        for &(word, _) in exit[s].iter().filter(|&&(_, count)| count == NONE) {
            let l = word & !place::BARE_LOCAL;
            if e.b.local_flags[l as usize] & local_flags::PARAM != 0 || caps.contains(&l) {
                e.release(word, CANCELLED, false)?;
            }
        }
        if !e.out.is_empty() {
            let (first, out) = (
                spans.last().map_or(u32_of(n), |s: &(u32, u32, u32)| s.2),
                std::mem::take(&mut e.out),
            );
            let list = e.b.push_record(&out);
            cold.push((root, e.row(Tag::Block, [list, NONE], Ty::VOID)));
            spans.push((NONE, first, u32_of(e.b.len())));
        }
    }
    let b = e.b;
    chains.finish(b);
    unread_flags(b, &topo, &mut gone, &mut blocks);
    b.exit_empty.clear();
    b.cancel.extend(cold);
    blocks.sort_stable();
    blocks.dedup();
    for blk in blocks {
        let mut list = Vec::new();
        for &x in b.record(b.data[blk as usize][0]) {
            list.extend(put.get(&(x, false)).into_iter().flatten());
            list.extend(Some(x).filter(|&x| !gone[x as usize]));
        }
        list.extend(put.get(&(blk, true)).into_iter().flatten());
        b.data[blk as usize][0] = b.push_record(&list);
    }
    super::scopes::place(b, n, spans, &gone)?;
    b.cancel.sort_stable();
    // The last lowering: what is left is the backend's (`owned::lowered`).
    b.phase = crate::ir::Phase::Elaborated;
    Ok(())
}

/// The root block of a cell's release, in `b`, whose parameter local `x`
/// is the address of a `ty` with its drop slots after it: the open drop of
/// `*x` over them (`hd_layout::shims`, [`IntrinsicOp::CellFlag`]).
///
/// # Errors
/// None today: a cell's open drop opens only parts `parts` names.
pub fn cell_drop(
    b: &mut Body,
    x: u32,
    ty: Ty,
    parts: &Parts,
    opens: &dyn Fn(Ty) -> bool,
) -> Result<u32, String> {
    let (key, syn) = (Key::Local(x), NodeIdx::NONE);
    let cells = Vec::new();
    let (flags, out, paths) = (HashMap::default(), Vec::new(), Vec::new());
    let mut e = Elab {
        b,
        parts,
        opens,
        flags,
        cells,
        out,
        key,
        paths,
        reason: super::reason::LAST_USE,
        syn,
        param_of: Vec::new(),
        sub: NONE,
    };
    let list = e.cell(&mut vec![place::PROJ_DEREF], ty)?;
    let list = e.b.push_record(&list);
    Ok(e.row(Tag::Block, [list, NONE], Ty::VOID))
}

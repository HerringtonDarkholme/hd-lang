//! A clamped local as an upper bound for the loop table's test rows: after
//! `if e > n: e = n`, `e` is `min(e, n)`, so `e <= n` on both ways out of
//! the `If`. LLVM reaches the same fact in two steps, `SimplifyCFG`
//! folding the clamp into `umin(e, n)` and `ConstraintElimination` adding
//! `umin(e, n) <= n`; Go's `prove` learns it from the branch facts of the
//! `If`'s two edges joined at the `Phi` (`addLocalFacts`'s min and max
//! cases). hd's TIR has no `Phi`: the join is the read of `e` that every
//! store of `e` reaching it passes through the clamp ([`Lists::clamped`]).
//!
//! The fact is an upper bound only. A count of rounds or pushes needs the
//! exact value, so only the table's test rows read it, never
//! [`Lists::loop_value`].
//!
//! Cost: per loop test bound, the blocks around its read, and per block
//! the stores of the clamped local.

use hd_tir::ir::{NONE, Nest, PrimOp, Ref, Tag, place};

use super::lengths::Value;
use super::{Lists, read_local, scans, usize_ty};

impl Lists<'_> {
    /// The source of `n` when `r` reads a `usize` local `e` whose every
    /// store that reaches `r` passes through `if e > n: e = n` (or
    /// `e >= n`, `n < e`, `n <= e`), and `n` stands for one value on
    /// every round of loop `l`: a constant, a local nothing stores, or a
    /// value computed before the loop. Then `e <= n` where `r` reads it.
    ///
    /// Walking out from `r`, block by block, the last statement before
    /// `r`'s that stores `e` must be the clamp: a store in a later
    /// statement of the same block reaches `r` only round a loop, and
    /// each loop crossed on the way out must store no `e` at all, while a
    /// loop around the clamp runs it again before `r`.
    pub(super) fn clamped(&self, l: u32, r: u32) -> Option<u32> {
        let (b, topo) = (self.b, self.topo);
        let e = read_local(b, r)?;
        if self.ty_of(r) != usize_ty() || !self.plain_index_local(e) {
            return None;
        }
        let stores = &self.sets.stores[e];
        for (blk, pos) in Nest::block_path(topo, b, r)? {
            scans(stores.len());
            let last = stores
                .iter()
                .filter_map(|&(s, _)| self.nest.child_above(blk, s))
                .filter(|&h| (topo.pos[h as usize] as usize) < pos)
                .max_by_key(|&h| topo.pos[h as usize]);
            if let Some(h) = last {
                let n = self.clamp_of(blk, h, e)?;
                return self.held_value(l, n).then_some(n);
            }
            let owner = topo.owner[blk as usize];
            if owner != NONE
                && b.tags[owner as usize] == Tag::Loop
                && stores.iter().any(|&(s, _)| self.in_loop(s, owner))
            {
                return None;
            }
        }
        None
    }

    /// The source of `n` when statement `h` of block `blk` is `if e > n:
    /// e = n` for local `e`, in any of the four comparisons: its condition
    /// reads `e` in `blk` with no store of `e` between that read and `h`;
    /// its first arm, a block nothing breaks to, ends its stores of `e`
    /// with a statement `e = n`; its second arm, if any, stores no `e`.
    /// Where the condition fails `e <= n` already; where it holds, `e`
    /// leaves the arm as `n`.
    fn clamp_of(&self, blk: u32, h: u32, e: usize) -> Option<u32> {
        let (b, topo) = (self.b, self.topo);
        if b.tags[h as usize] != Tag::If {
            return None;
        }
        let c = self.source(b.data[h as usize][0]);
        if Ref(c).as_inst().is_none() || b.tags[c as usize] != Tag::Prim {
            return None;
        }
        let &[x, y] = b.record(b.data[c as usize][1]) else {
            return None;
        };
        let (read, n) = match PrimOp::from_u32(b.data[c as usize][0])? {
            PrimOp::Gt | PrimOp::Ge => (x, y),
            PrimOp::Lt | PrimOp::Le => (y, x),
            _ => return None,
        };
        if read_local(b, read) != Some(e) || topo.blk[read as usize] != blk {
            return None;
        }
        let (from, to) = (topo.pos[read as usize], topo.pos[h as usize]);
        let stores = &self.sets.stores[e];
        if stores.iter().any(|&(s, _)| {
            self.nest
                .child_above(blk, s)
                .is_some_and(|k| (from..to).contains(&topo.pos[k as usize]))
        }) {
            return None;
        }
        let (then, other) = match *b.record(b.data[h as usize][1]) {
            [t] => (t, NONE),
            [t, o] => (t, o),
            _ => return None,
        };
        if other != NONE
            && stores
                .iter()
                .any(|&(s, _)| self.nest.child_above(other, s).is_some())
        {
            return None;
        }
        if b.tags[then as usize] != Tag::Block || topo.label_of[then as usize] != NONE {
            return None;
        }
        let last = stores
            .iter()
            .filter_map(|&(s, value)| Some((self.nest.child_above(then, s)?, s, value)))
            .max_by_key(|&(k, _, _)| topo.pos[k as usize])?;
        let (k, s, value) = last;
        let n = self.source(n);
        let whole = b.data[s as usize][0] == hd_tir::ir::u32_of(e) | place::BARE_LOCAL;
        (k == s && whole && value != NONE && self.one_source(self.source(value), n)).then_some(n)
    }

    /// Whether sources `a` and `c` are one value: the same instruction or
    /// constant, or reads of one local nothing stores.
    fn one_source(&self, a: u32, c: u32) -> bool {
        let b = self.b;
        if a == c {
            return true;
        }
        if let Some(x) = read_local(b, a)
            && read_local(b, c) == Some(x)
        {
            return self.sets.stores[x].is_empty() && self.plain_index_local(x);
        }
        self.const_usize(a).is_some() && self.const_usize(a) == self.const_usize(c)
    }

    /// Whether value `n` stands for one value on every round of loop `l`:
    /// a constant, a local nothing stores, or a value computed before it.
    fn held_value(&self, l: u32, n: u32) -> bool {
        if self.const_usize(n).is_some() {
            return true;
        }
        if let Some(x) = read_local(self.b, n) {
            return self.sets.stores[x].is_empty() && self.plain_index_local(x);
        }
        Ref(n).as_inst().is_some() && self.computed_before(n, l)
    }

    /// The [`Value`] a test bound `r` of loop `l` stays at or below
    /// through a clamp ([`Lists::clamped`]); `None` for a constant one.
    pub(super) fn clamped_value(&self, l: u32, r: u32) -> Option<Value> {
        let n = self.clamped(l, r)?;
        if self.const_usize(n).is_some() {
            return None;
        }
        Some(match read_local(self.b, n) {
            Some(x) => Value::Local(hd_tir::ir::u32_of(x)),
            None => Value::Inst(n),
        })
    }
}

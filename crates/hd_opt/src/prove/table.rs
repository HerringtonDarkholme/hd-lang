//! One loop's table of interval facts and the bounds check that reads
//! it (#2730). As LLVM's `ConstraintElimination` keeps facts from
//! dominating conditions in one system and asks it whether an access's
//! check holds, each row bounds a `usize` local where some reads of it
//! see the value the fact describes ([`Fact`]); a check decomposes its
//! index into reads, constants, `+`, `- 1` and a masked index, as
//! `ConstraintElimination`'s `decompose` splits a value into variables
//! and a constant, and adds up their bounds ([`Lists::within`]).
//!
//! The rows of loop `l`, on the continuing edge of its canonical test:
//! - each conjunct of the test, which holds where the test went on:
//!   `i < n` or `i <= n`, `n` a constant or a local clamped to one by
//!   `if n > m: n = m` ([`Lists::upper_of`], [`super::clamp`]);
//!   `len - at >= C`, `len` a string's byte length that `at` never passes
//!   ([`Lists::rises_within`]); and a comparison that shows a local above
//!   zero ([`Lists::positive_operand`]);
//! - `k < c` or `k <= c` of an `If` around the loop, `k` stored only
//!   before it, read anywhere inside its arm ([`Lists::offset_bounds`]).
//!
//! A check is one of a `std.simd` lane (below the vector's lane count)
//! or a `load_str` (the load's width within the string).
//!
//! Cost: per loop, one pass over its test's conjuncts; per access, at most 32 terms of its index, each with its
//! local's rows and, for a test row, a binary search for its stores in
//! the loop and a pass over those; the offset rows, a walk of the blocks
//! around the loop, at most once per loop and only when a term has no
//! row. A string row adds [`Lists::rises_within`]'s pass over its
//! offset local's stores, once per row.

use std::cell::OnceCell;

use hd_tir::ir::{Body, NONE, PrimOp, Ref, Tag, VecOp, local_flags};

use super::{Lists, read_local, scans, usize_ty};

/// Walk the implied conjuncts once per SSA node. Both operands can
/// name the same subtree. The outcome stays fixed throughout this walk.
pub(super) fn terms(b: &Body, root: u32, outcome: bool) -> impl Iterator<Item = u32> + '_ {
    let mut pending = vec![root];
    let mut seen = hd_base::HashSet::default();
    std::iter::from_fn(move || {
        while let Some(t) = pending.pop() {
            scans(1);
            if !seen.insert(t) {
                continue;
            }
            if Ref(t).as_inst().is_some()
                && matches!(
                    (b.tags[t as usize], outcome),
                    (Tag::And, true) | (Tag::Or, false)
                )
            {
                let [p, q] = b.data[t as usize];
                pending.extend([p, b.data[q as usize][1]]);
            } else {
                return Some(t);
            }
        }
        None
    })
}

/// What bounds a `usize` value from above.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Upper {
    Const(u64),
    /// A string local's byte length.
    Text(usize),
}

/// Which reads of its local a [`Fact`] holds at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Valid {
    /// A read in the loop after its test that sees the value the test
    /// read: every store of the local in the loop is among the loop's
    /// own statements and comes after the read.
    Test,
    /// Any read inside block `arm`, which holds the loop.
    Arm(u32),
}

/// One row: where `valid` holds, `local + slack <= upper` for
/// `upper: Some((upper, slack))`, and `local >= low`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Fact {
    pub(super) local: usize,
    pub(super) upper: Option<(Upper, u64)>,
    pub(super) low: u64,
    pub(super) valid: Valid,
}

/// Loop `l`'s table: its rows and, built on first use, the offset rows
/// of the `If`s around it.
pub(super) struct Table {
    l: u32,
    test: u32,
    outcome: bool,
    pub(super) facts: Vec<Fact>,
    arms: OnceCell<Vec<Fact>>,
}

impl Lists<'_> {
    /// Loop `l`'s proven element and vector accesses: each whose index
    /// its table bounds within the list, vector or string.
    pub(super) fn proofs(&self, l: u32, release: bool) -> Vec<usize> {
        let b = self.b;
        let guard = self.loop_guard(l);
        let accesses = match guard {
            Some(_) => self.loop_accesses(l),
            None if release => {
                let own = self.nest.own(l);
                scans(own.len());
                own.to_vec()
            }
            None => return Vec::new(),
        };
        let table = self.table(l, guard);
        // A saved scalar can leave the block containing the comparison.
        // Recover its induction at most once per loop using the shared
        // field census, only when the interval table misses.
        let induction = OnceCell::new();
        let below = |index, access, capacity: u32| {
            let Some(ind) = induction.get_or_init(|| self.induction(l)).as_ref() else {
                return false;
            };
            self.const_usize(ind.len)
                .is_some_and(|limit| limit <= u64::from(capacity))
                && self.guarded_by(ind, access)
                && self.induction_index(ind, index)
        };
        let mut out = Vec::new();
        for x in accesses {
            let proven = b.tags[x as usize] == Tag::Vector && {
                let args = b.record(b.data[x as usize][1]);
                match (VecOp::from_u32(b.data[x as usize][0]), args) {
                    (Some(VecOp::Lane | VecOp::WithLane | VecOp::Test), [v, k, ..]) => {
                        self.cx.vector_lanes(self.ty_of(*v)).is_some_and(|n| {
                            self.within(&table, *k, &Upper::Const(n.into()), 1) || below(*k, x, n)
                        })
                    }
                    (Some(VecOp::LoadStr), [s, r]) => self
                        .text_local(*s)
                        .zip(self.cx.vector_lanes(b.ty[x as usize]))
                        .is_some_and(|(t, w)| self.within(&table, *r, &Upper::Text(t), w.into())),
                    _ => false,
                }
            };
            if proven {
                out.push(x as usize);
            }
        }
        out
    }

    /// Loop `l`'s rows (module docs); none past the offset rows when the
    /// loop has no canonical `test` (`NONE`).
    fn table(&self, l: u32, guard: Option<(u32, bool)>) -> Table {
        let (test, exits_on_true) = guard.unwrap_or((NONE, false));
        let outcome = !exits_on_true;
        let b = self.b;
        let mut facts = Vec::new();
        if test != NONE {
            for c in terms(b, b.data[test as usize][0], outcome) {
                self.test_facts(l, c, outcome, &mut facts);
            }
        }
        Table {
            l,
            test,
            outcome,
            facts,
            arms: OnceCell::new(),
        }
    }

    /// The rows conjunct `c` of loop `l`'s test gives.
    fn test_facts(&self, l: u32, c: u32, holds: bool, out: &mut Vec<Fact>) {
        let b = self.b;
        let test_fact = |local: usize, upper, low| Fact {
            local,
            upper,
            low,
            valid: Valid::Test,
        };
        let tested = |r: u32| {
            read_local(b, r).filter(|&x| {
                self.ty_of(r) == usize_ty()
                    && !(self.cell)(x)
                    && b.local_flags[x] & local_flags::CAPTURED_ASSIGNED == 0
            })
        };
        if let Some(n) = self.positive_operand(c, holds)
            && let Some(local) = tested(n)
        {
            out.push(test_fact(local, None, 1));
        }
        if holds && let Some((at, text, c)) = self.offset_cond(c) {
            if self.rises_within(at, text) {
                out.push(test_fact(at, Some((Upper::Text(text), c)), 0));
            }
            return;
        }
        let Some((_, [cur, end], slack)) =
            super::ordered_bound(b, self.facts.conditions.implied(b, (c, holds)))
        else {
            return;
        };
        let Some(local) = tested(cur) else {
            return;
        };
        if let Some(upper) = self.upper_of(l, end) {
            out.push(test_fact(local, Some((upper, slack)), 0));
        }
    }

    /// The bound `end` of loop `l`'s test stands for: a constant, read
    /// from a local set once before the loop (`for i in 0..n`) or a
    /// clamp's.
    pub(super) fn upper_of(&self, l: u32, end: u32) -> Option<Upper> {
        let b = self.b;
        let bound = read_local(b, end);
        if self.ty_of(end) != usize_ty()
            || bound.is_some_and(|x| {
                (self.cell)(x) || b.local_flags[x] & local_flags::CAPTURED_ASSIGNED != 0
            })
        {
            return None;
        }
        let len = match bound {
            Some(bound) => match &self.sets.stores[bound][..] {
                [(set, value)] if self.dominates(*set, l) => self.source(*value),
                [] | [_] => return None,
                _ => end,
            },
            None => self.source(end),
        };
        // A clamped bound stays at or below its clamp's value, which
        // holds on every round.
        let len = self.clamped(l, len).unwrap_or(len);
        self.const_usize(len).map(Upper::Const)
    }

    /// Whether `index + need <= want` at access `x`: `index` is a sum of
    /// at most 32 terms, through `+`, once-set locals and `- 1`, each a
    /// constant or a read its table bounds; one term bounded by `want`
    /// itself when `want` is a string's length, every other by a
    /// constant. No partial sum wraps:
    /// each term is at least zero, a `- 1` applies to a read at least 1,
    /// and each partial sum is at most the whole.
    pub(super) fn within(&self, table: &Table, index: u32, want: &Upper, need: u64) -> bool {
        let b = self.b;
        // `index <= want - slack + konst`, or `index <= konst` for a
        // constant `want`.
        let (mut slack, mut konst, mut terms) = (None::<u64>, 0i128, vec![(index, 0u64)]);
        for _ in 0..32 {
            let Some((t, minus)) = terms.pop() else {
                let cap = match (want, slack) {
                    (Upper::Const(n), None) => i128::from(*n),
                    (Upper::Const(_), Some(_)) | (_, None) => return false,
                    (_, Some(s)) => i128::from(s),
                };
                return konst + i128::from(need) <= cap;
            };
            let v = self.source(t);
            if let Some(c) = self.const_usize(v) {
                if c < minus {
                    return false;
                }
                konst += i128::from(c - minus);
                continue;
            }
            if minus == 0 && self.is_op(v, Tag::Prim, PrimOp::Add as u32) {
                terms.extend(b.record(b.data[v as usize][1]).iter().map(|&r| (r, 0)));
                continue;
            }
            if minus == 0
                && let Some(r) = self.minus_one_of(v)
            {
                terms.push((r, 1));
                continue;
            }
            let Some(local) = read_local(b, v) else {
                return false;
            };
            let mut bound = self.bound(table, &table.facts, local, v, want);
            if bound.1.is_none() && bound.2.is_none() {
                let arms = table.arms.get_or_init(|| self.offset_bounds(table.l));
                let more = self.bound(table, arms, local, v, want);
                bound = (bound.0.max(more.0), more.1, more.2);
            }
            let (low, mine, cap) = bound;
            if low < minus {
                return false;
            }
            konst -= i128::from(minus);
            match (mine, cap) {
                (Some(s), _) if slack.is_none() => slack = Some(s),
                (_, Some(c)) => konst += c,
                _ => return false,
            }
        }
        false
    }

    /// What `facts` that hold at read `v` of `local` give it: its least
    /// value, the most slack of a bound by `want`, and its least
    /// constant bound.
    fn bound(
        &self,
        table: &Table,
        facts: &[Fact],
        local: usize,
        v: u32,
        want: &Upper,
    ) -> (u64, Option<u64>, Option<i128>) {
        let (mut low, mut mine, mut cap) = (0, None, None::<i128>);
        for f in facts.iter().filter(|f| f.local == local) {
            if !self.holds(table, f.valid, local, v) {
                continue;
            }
            low = low.max(f.low);
            match &f.upper {
                Some((Upper::Const(c), s)) => {
                    let c = i128::from(*c) - i128::from(*s);
                    cap = Some(cap.map_or(c, |k| k.min(c)));
                }
                Some((u, s)) if u == want => mine = mine.max(Some(*s)),
                Some(_) | None => {}
            }
        }
        (low, mine, cap)
    }

    /// Whether a row of `local` that holds at `valid` holds at read `v`.
    fn holds(&self, table: &Table, valid: Valid, local: usize, v: u32) -> bool {
        let l = table.l;
        match valid {
            Valid::Arm(arm) => self.nest.child_above(arm, v).is_some(),
            Valid::Test => {
                // The loop's instructions lie in `first[l]..l`, and a
                // local's stores are in instruction order: a binary
                // search finds those in the loop, not a pass over all.
                if !self.in_loop(v, l) || !self.after_test(table.test, table.outcome, v) {
                    return false;
                }
                let stores = &self.sets.stores[local];
                let from = stores.partition_point(|&(s, _)| s < self.topo.first[l as usize]);
                let mut seen = 0;
                let held = stores[from..]
                    .iter()
                    .take_while(|&&(s, _)| s < l)
                    .inspect(|_| seen += 1)
                    .filter(|&&(s, _)| self.in_loop(s, l))
                    .all(|&(s, _)| self.topo.loop_of[s as usize] == l && self.dominates(v, s));
                scans(seen);
                held
            }
        }
    }

    /// The offset rows of loop `l` (module docs): `k < c` or `k <= c`, an
    /// operand of the `&&` condition of an `If` whose first arm holds the
    /// loop, `k` a plain `usize` local every store of which comes before
    /// that `If` (a parameter has none), read inside that arm. O(the
    /// blocks around the loop and their conditions' `&&` operands).
    fn offset_bounds(&self, l: u32) -> Vec<Fact> {
        let (b, topo) = (self.b, self.topo);
        let mut out = Vec::new();
        let mut cur = l;
        while !topo.is_root[cur as usize] && topo.blk[cur as usize] != NONE {
            let arm = topo.blk[cur as usize];
            let test = topo.owner[arm as usize];
            cur = arm;
            if test == NONE
                || b.tags[test as usize] != Tag::If
                || b.record(b.data[test as usize][1]).first() != Some(&arm)
            {
                continue;
            }
            for t in terms(b, b.data[test as usize][0], true) {
                let slack = if self.is_op(t, Tag::Prim, PrimOp::Lt as u32) {
                    1
                } else if self.is_op(t, Tag::Prim, PrimOp::Le as u32) {
                    0
                } else {
                    continue;
                };
                if let [k, c] = *b.record(b.data[t as usize][1])
                    && let Some(k) = read_local(b, k)
                    && let Some(c) = self.const_usize(c)
                    && b.local_ty[k] == usize_ty()
                    && self.plain_index_local(k)
                    && self.sets.stores[k]
                        .iter()
                        .all(|&(st, _)| self.dominates(st, test))
                {
                    out.push(Fact {
                        local: k,
                        upper: Some((Upper::Const(c), slack)),
                        low: 0,
                        valid: Valid::Arm(arm),
                    });
                }
            }
        }
        out
    }
}

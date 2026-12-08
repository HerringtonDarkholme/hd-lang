//! One loop's table of interval facts and the bounds check that reads
//! it (#2730). As LLVM's `ConstraintElimination` keeps facts from
//! dominating conditions in one system and asks it whether an access's
//! check holds, each row bounds a `usize` local where some reads of it
//! see the value the fact describes ([`Fact`]); a check decomposes its
//! index into reads, constants, `+`, `- 1` and a masked index, as
//! `ConstraintElimination`'s `decompose` splits a value into variables
//! and a constant, and adds up their bounds ([`Lists::within`]).
//!
//! The rows of loop `l`, whose canonical test leaves it in its second
//! arm:
//! - each conjunct of the test, which holds where the test went on:
//!   `i < n` or `i <= n`, `n` a constant or the length of a list the
//!   loop keeps, or a local clamped to one by `if n > m: n = m`
//!   ([`Lists::upper_of`], [`super::clamp`]); `len - at >= C`, `len` a string's
//!   byte length that `at` never passes ([`Lists::rises_within`]); and
//!   a comparison that shows a local above zero
//!   ([`Lists::positive_operand`]);
//! - a falling local `v`, set once before the loop from an index an
//!   earlier access checked against a list, and changed in the loop only
//!   by `v = v - 1` where the test showed it above zero: below that
//!   list's length anywhere in the loop ([`Lists::falling`]);
//! - `k < c` or `k <= c` of an `If` around the loop, `k` stored only
//!   before it, read anywhere inside its arm ([`Lists::offset_bounds`]).
//!
//! In release, `y & (xs.len() - 1)` behind a test that the length is
//! above zero is below `xs.len()` (#1713, [`Lists::masked_index`]); a
//! test `i < n` or `i <= n` also gives a row against `n`'s value, a
//! local nothing stores or one computed before the loop, or the value a
//! clamp holds `n` at or below, which bounds
//! `i` below the length of a list built with at least `n` elements, and
//! a constant row bounds an index below a list built with at least that
//! many ([`Lists::min_len`]).
//!
//! A check is one of a list element (below the list's length), a
//! `std.simd` lane (below the vector's lane count), or a `load_str`
//! (the load's width within the string).
//!
//! Cost: per loop, one pass over its test's conjuncts, and per falling
//! candidate its two stores and the accesses that index by its entry
//! local; per access, at most 32 terms of its index, each with its
//! local's rows and, for a test row, a binary search for its stores in
//! the loop and a pass over those; the offset rows, a walk of the blocks
//! around the loop, at most once per loop and only when a term has no
//! row. A string row adds [`Lists::rises_within`]'s pass over its
//! offset local's stores, once per row.

use std::cell::OnceCell;

use hd_base::SliceSort as _;

use hd_tir::ir::{IntrinsicOp, NONE, PrimOp, Ref, Tag, VecOp, local_flags};

use super::lengths::Value;
use super::{ListRoot, Lists, access_index, init_and_step, read_local, scans, usize_ty};

/// What bounds a `usize` value from above.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Upper {
    Const(u64),
    /// A list's length, which it keeps through the loop.
    List(ListRoot),
    /// A string local's byte length.
    Text(usize),
    /// In release, a value a list's length is at least
    /// ([`Lists::min_len`]).
    Value(Value),
}

/// Which reads of its local a [`Fact`] holds at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Valid {
    /// A read in the loop after its test that sees the value the test
    /// read: every store of the local in the loop is among the loop's
    /// own statements and comes after the read.
    Test,
    /// Any read in the loop.
    Loop,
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
    pub(super) facts: Vec<Fact>,
    arms: OnceCell<Vec<Fact>>,
    release: bool,
}

impl Lists<'_> {
    /// Loop `l`'s proven element and vector accesses: each whose index
    /// its table bounds within the list, vector or string.
    pub(super) fn proofs(&self, l: u32, release: bool) -> Vec<usize> {
        let b = self.b;
        let guard = self
            .loop_guard(l)
            .and_then(|(t, first)| (!first).then_some(t));
        let accesses = match guard {
            Some(_) => self.loop_accesses(l),
            None if release => {
                let own = self.nest.own(l);
                scans(own.len());
                own.to_vec()
            }
            None => return Vec::new(),
        };
        let table = self.table(l, guard.unwrap_or(NONE), release);
        let mut out = Vec::new();
        for x in accesses {
            let proven = if b.tags[x as usize] == Tag::Vector {
                let args = b.record(b.data[x as usize][1]);
                match (VecOp::from_u32(b.data[x as usize][0]), args) {
                    (Some(VecOp::Lane | VecOp::WithLane | VecOp::Test), [v, k, ..]) => self
                        .cx
                        .vector_lanes(self.ty_of(*v))
                        .is_some_and(|n| self.within(&table, *k, x, &Upper::Const(n.into()), 1)),
                    (Some(VecOp::LoadStr), [s, r]) => self
                        .text_local(*s)
                        .zip(self.cx.vector_lanes(b.ty[x as usize]))
                        .is_some_and(|(t, w)| {
                            self.within(&table, *r, x, &Upper::Text(t), w.into())
                        }),
                    _ => false,
                }
            } else {
                self.elem_access(x as usize).is_some_and(|(root, index)| {
                    self.within(&table, index, x, &Upper::List(root), 1)
                })
            };
            if proven {
                out.push(x as usize);
            }
        }
        out
    }

    /// Loop `l`'s rows (module docs); none past the offset rows when the
    /// loop has no canonical `test` (`NONE`).
    pub(super) fn table(&self, l: u32, test: u32, release: bool) -> Table {
        let b = self.b;
        let mut facts = Vec::new();
        if test != NONE {
            let mut terms = vec![b.data[test as usize][0]];
            while let Some(c) = terms.pop() {
                scans(1);
                if Ref(c).as_inst().is_some() && b.tags[c as usize] == Tag::And {
                    let [p, q] = b.data[c as usize];
                    terms.extend([p, b.data[q as usize][1]]);
                    continue;
                }
                self.test_facts(l, c, release, &mut facts);
            }
            self.falling(l, test, &mut facts);
        }
        Table {
            l,
            test,
            facts,
            arms: OnceCell::new(),
            release,
        }
    }

    /// The rows conjunct `c` of loop `l`'s test gives.
    fn test_facts(&self, l: u32, c: u32, release: bool, out: &mut Vec<Fact>) {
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
        if let Some(n) = self.positive_operand(c, true)
            && let Some(local) = tested(n)
        {
            out.push(test_fact(local, None, 1));
        }
        if let Some((at, text, c)) = self.offset_cond(c) {
            if self.rises_within(at, text) {
                out.push(test_fact(at, Some((Upper::Text(text), c)), 0));
            }
            return;
        }
        let slack = if self.is_op(c, Tag::Prim, PrimOp::Lt as u32) {
            1
        } else if self.is_op(c, Tag::Prim, PrimOp::Le as u32) {
            0
        } else {
            return;
        };
        let [cur, end] = *b.record(b.data[c as usize][1]) else {
            return;
        };
        let Some(local) = tested(cur) else {
            return;
        };
        if let Some(upper) = self.upper_of(l, c, end) {
            out.push(test_fact(local, Some((upper, slack)), 0));
        }
        if release && let Some(v) = self.test_value(l, end) {
            out.push(test_fact(local, Some((Upper::Value(v), slack)), 0));
        }
    }

    /// The value test bound `end` of loop `l` stands for on every round:
    /// a local nothing stores, or a value computed before the loop that a
    /// local set once before it holds or `end` is.
    fn test_value(&self, l: u32, end: u32) -> Option<Value> {
        let b = self.b;
        if self.ty_of(end) != usize_ty() {
            return None;
        }
        let r = match read_local(b, end) {
            Some(x) if !self.plain_index_local(x) => return None,
            Some(x) => match self.sets.stores[x][..] {
                [] => end,
                [(set, value)] if self.dominates(set, l) => value,
                _ => return self.clamped_value(l, end),
            },
            None => end,
        };
        if self.const_usize(self.source(r)).is_some() {
            return None;
        }
        self.loop_value(l, r)
            .or_else(|| self.clamped_value(l, self.source(r)))
    }

    /// The bound `end` of comparison `lt` in loop `l`'s test stands for:
    /// a constant, or the length of a list the loop keeps, read from a
    /// local set once before the loop (`for i in 0..n`) or computed
    /// before the comparison on each iteration (`while i < xs.len()`,
    /// #2186).
    pub(super) fn upper_of(&self, l: u32, lt: u32, end: u32) -> Option<Upper> {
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
        let (len, clamped) = match self.clamped(l, len) {
            Some(n) => (n, true),
            None => (len, false),
        };
        if let Some(n) = self.const_usize(len) {
            return Some(Upper::Const(n));
        }
        let held = clamped
            || self.computed_before(len, l)
            || bound.is_none() && self.computed_before(len, lt);
        if !held || !self.is_op(len, Tag::Intrinsic, IntrinsicOp::ListLen as u32) {
            return None;
        }
        let root = self.list_root(*b.record(b.data[len as usize][1]).first()?)?;
        self.keeps_length(&root, l, len)
            .then_some(Upper::List(root))
    }

    /// Whether `index + need <= want` at access `x`: `index` is a sum of
    /// at most 32 terms, through `+`, once-set locals and `- 1`, each a
    /// constant, a read its table bounds, or in release a masked index;
    /// one term bounded by `want` itself when `want` is a list's or a
    /// string's length, every other by a constant. No partial sum wraps:
    /// each term is at least zero, a `- 1` applies to a read at least 1,
    /// and each partial sum is at most the whole.
    pub(super) fn within(
        &self,
        table: &Table,
        index: u32,
        x: u32,
        want: &Upper,
        need: u64,
    ) -> bool {
        let b = self.b;
        // `index <= want - slack + konst`, or `index <= konst` for a
        // constant `want`.
        let (mut slack, mut konst, mut terms) = (None::<u64>, 0i128, vec![(index, 0u64)]);
        for _ in 0..32 {
            let Some((t, minus)) = terms.pop() else {
                let cap = match (want, slack) {
                    (Upper::Const(n), None) => i128::from(*n),
                    // Constant caps against a list whose length is at
                    // least a constant.
                    (Upper::List(root), None) if table.release => {
                        match self.min_len(root, table.l) {
                            Some(m) if m.plus > 0 => i128::from(m.plus),
                            _ => return false,
                        }
                    }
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
            if minus == 0
                && slack.is_none()
                && table.release
                && let Upper::List(root) = want
                && self.masked_index(table.l, root, v, x)
            {
                slack = Some(1);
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
                // `local + s <= v` and `v + plus <= len`.
                Some((Upper::Value(v), s))
                    if let Upper::List(root) = want
                        && let Some(m) = self.min_len(root, table.l)
                        && m.value == Some(*v) =>
                {
                    mine = mine.max(Some(s.saturating_add(m.plus)));
                }
                Some(_) | None => {}
            }
        }
        (low, mine, cap)
    }

    /// Whether a row of `local` that holds at `valid` holds at read `v`.
    fn holds(&self, table: &Table, valid: Valid, local: usize, v: u32) -> bool {
        let l = table.l;
        match valid {
            Valid::Loop => self.in_loop(v, l),
            Valid::Arm(arm) => self.nest.child_above(arm, v).is_some(),
            Valid::Test => {
                // The loop's instructions lie in `first[l]..l`, and a
                // local's stores are in instruction order: a binary
                // search finds those in the loop, not a pass over all.
                if !self.in_loop(v, l) || !self.after_test(table.test, v) {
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

    /// Whether `v`, an index of access `x` in loop `l`, is `y & (n - 1)`
    /// in either order, `n` a length of list `root` that a test showed
    /// above zero before the `&` runs ([`Lists::positive_len`]), `root`
    /// keeping its length from both length reads through the loop, and
    /// `x` among the loop's own instructions. Unsigned, `y & m <= m`, and
    /// with the length above zero `n - 1` does not wrap.
    fn masked_index(&self, l: u32, root: &ListRoot, v: u32, x: u32) -> bool {
        if self.topo.loop_of[x as usize] != l {
            return false;
        }
        let Some((n, and)) = self.masked_len(root, v) else {
            return false;
        };
        let Some(t) = self.positive_len(root, and) else {
            return false;
        };
        let keeps = |d: u32| self.dominates(d, x) && self.keeps_length(root, l, d);
        keeps(n) && keeps(t)
    }

    /// The falling rows (module docs): for each local `v` a test row
    /// shows above zero, that the loop changes only by one `v = v - 1`
    /// read after the test, and that is set once before the loop from a
    /// local `u` that a dominating access of list `xs` used as its index,
    /// unchanged since: `v + 1 <= xs.len()` anywhere in the loop, while
    /// `xs` keeps its length from that access through the loop.
    fn falling(&self, l: u32, test: u32, facts: &mut Vec<Fact>) {
        let b = self.b;
        let mut candidates: Vec<usize> = facts
            .iter()
            .filter(|f| f.low >= 1 && f.valid == Valid::Test)
            .map(|f| f.local)
            .collect();
        candidates.sort_stable();
        candidates.dedup();
        for v in candidates {
            if !self.plain_index_local(v) {
                continue;
            }
            let Some([init, dec]) = init_and_step(&self.sets.stores[v], |x| self.in_loop(x, l))
            else {
                continue;
            };
            if self.in_loop(init.0, l)
                || !self.dominates(init.0, l)
                || self.topo.loop_of[dec.0 as usize] != l
                || !self.is_op(dec.1, Tag::Prim, PrimOp::Sub as u32)
            {
                continue;
            }
            let [before, one] = *b.record(b.data[dec.1 as usize][1]) else {
                continue;
            };
            if read_local(b, before) != Some(v)
                || self.const_usize(one) != Some(1)
                || self.topo.loop_of[before as usize] != l
                || !self.after_test(test, before)
            {
                continue;
            }
            // The value `v` enters with: local `u`, read where it is set.
            let Some(u) = read_local(b, init.1) else {
                continue;
            };
            if self.ty_of(init.1) != usize_ty() || !self.plain_index_local(u) {
                continue;
            }
            for root in self.checked_lists(l, u, init) {
                facts.push(Fact {
                    local: v,
                    upper: Some((Upper::List(root), 1)),
                    low: 0,
                    valid: Valid::Loop,
                });
            }
        }
    }

    /// The lists an access checked local `u` against before store
    /// `init` of a falling local: its index reads `u`, which no store
    /// changes between that read and `init`'s, and the list keeps its
    /// length from that access through loop `l`.
    fn checked_lists(&self, l: u32, u: usize, init: (u32, u32)) -> Vec<ListRoot> {
        let b = self.b;
        let (at, reads) = self.sets.index_reads.get_or_init(|| {
            let mut edges = Vec::new();
            for x in 0..b.len() {
                if let Some(local) = access_index(b, x).and_then(|r| read_local(b, r)) {
                    edges.push((hd_tir::ir::u32_of(local), hd_tir::ir::u32_of(x)));
                }
            }
            scans(b.len());
            hd_tir::ir::csr(b.local_ty.len(), edges.iter().copied())
        });
        let mut roots: Vec<ListRoot> = Vec::new();
        for &x in &reads[at[u] as usize..at[u + 1] as usize] {
            let Some((root, index)) = self.elem_access(x as usize) else {
                continue;
            };
            if roots.contains(&root)
                || read_local(b, index) != Some(u)
                || !self.dominates(x, init.1)
            {
                continue;
            }
            // Every statement of the index read's block through the one
            // that holds the store of `v`: a path leaving them reaches
            // that store again only through the read.
            let blk = self.topo.blk[index as usize];
            let Some(holder) = self.nest.child_above(blk, init.0) else {
                continue;
            };
            let from = self.topo.pos[index as usize] as usize;
            let to = self.topo.pos[holder as usize] as usize;
            let between = self.nest.statements(b, blk, from, to);
            scans(between.len());
            if between.iter().any(|&y| {
                b.stored_local(y as usize)
                    .is_some_and(|(s, _)| s.idx() == u)
            }) {
                continue;
            }
            if self.keeps_length(&root, l, x) {
                roots.push(root);
            }
        }
        roots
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
            let mut terms = vec![b.data[test as usize][0]];
            while let Some(t) = terms.pop() {
                scans(1);
                if Ref(t).as_inst().is_some() && b.tags[t as usize] == Tag::And {
                    let [p, q] = b.data[t as usize];
                    terms.extend([p, b.data[q as usize][1]]);
                    continue;
                }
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

//! Dominated integer comparisons (#3015): a comparison whose operands a
//! dominating comparison already ordered folds to its constant, and a
//! bounds check it decides is cleared. `if i < n: (if i >= n: a else: b)`
//! keeps `b`, and `if start < size: bytes_at(text, start)` reads the byte
//! with no second test, once `size := bytes_len(text)`.
//!
//! This is LLVM's `ConstraintElimination` restricted to one pair of
//! operands at a time: facts from each branch's condition, decomposed
//! through `and` and `or`, scoped by the dominator tree's DFS numbers on a
//! stack, a signed and an unsigned domain, and a `cmp` whose operands
//! they decide replaced by its constant. The fact is Go `prove.go`'s
//! `relation`, the set of orderings `lt | eq | gt` two values may have in
//! one domain, and a bounds check is the comparison it makes, as Go
//! treats `IsInBounds` (`0 <= i < len`, unsigned) and `IsSliceInBounds`
//! (`i <= len`). hd differs in three ways:
//! - there is no constraint system: a fact decides only a comparison of
//!   the same two operands, so `a < b` and `b < c` do not give `a < c`.
//!   The common case, a std accessor's check after the caller's own test,
//!   is that one pair, and a lookup is one probe;
//! - operands are keyed by the places they read ([`super::Keys`]), with
//!   [`super`]'s memory and local generations for the kills, since TIR
//!   locals are not SSA. A length is its collection's place's
//!   [`Step::Len`], so `xs.len()` read twice is one key while nothing
//!   writes `xs`;
//! - an ordering is a variant of the three-variant `Ordering`, so a fact is
//!   a [`Set`] on the pair's node and the variant walk carries it, through
//!   `not`, `and`, `or` and the `if` statements a diverging arm leaves.
//!
//! A pair is kept per domain: the operands' type decides it (`Prim`'s
//! signedness), and a check's index and length are unsigned. Floats have
//! no total order and are left alone.
//!
//! The right-hand block of `and` runs where its left operand holds, of
//! `or` where it fails. In a chain `a && b && c`, each `and` whose left
//! operand is the `and` just before it adds only that one's right
//! operand, and every fact of the chain holds to the chain's end: each
//! condition is followed once, so a chain of `k` costs `k`, not `k²`.
//!
//! The checks: a `StrIndex`, a [`Check::At`] call (`index < len`), a
//! [`Check::Slice`] call (`start <= end`, `end <= len`), and each element
//! step of a place read, stored or lent (`index < len` of the list before
//! it). A cleared check is the instruction's `IntrinsicOp::IN_RANGE` bit,
//! its call's [`Body::clear_call_check`] mark, or the element's
//! `ELEM_UNCHECKED`, as `hd_opt::prove` sets it.
//!
//! Cost: one census pass over the instructions, a key per operand (one
//! step per place projection, as [`super::Walk::value_key`]), then at most
//! one lookup per comparison and per check need in the walk; each
//! condition operator is followed at most once per polarity per consumer
//! kind (an `if`, a short-circuit operand).

use super::{
    Body, HashMap, IntrinsicOp, NONE, Place, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Set, Since,
    Step, Tag, Ty, Walk, charge, u32_of,
};
use hd_tir::ir::Coercion;
use hd_types::Prim;

#[cfg(test)]
mod tests;

/// What a call of an `@intrinsic` function is to the comparison folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// `(collection) -> usize`: its length.
    Len,
    /// `(collection, index)`: checks `index < len`.
    At,
    /// `(collection, start, end)`: checks `start <= end <= len`.
    Slice,
}

/// The orderings, as variants of a [`Set`] on a pair's node: the first
/// key is less than, equal to, or greater than the second.
const LT: u64 = 1;
const EQ: u64 = 2;
const GT: u64 = 4;
const ALL: u64 = LT | EQ | GT;

/// The orderings of `(b, a)` given those of `(a, b)`.
fn mirror(m: u64) -> u64 {
    (m & EQ) | ((m & LT) << 2) | ((m & GT) >> 2)
}

/// The orderings under which comparison `op` holds.
fn holds(op: PrimOp) -> Option<u64> {
    Some(match op {
        PrimOp::Lt => LT,
        PrimOp::Le => LT | EQ,
        PrimOp::Gt => GT,
        PrimOp::Ge => EQ | GT,
        PrimOp::Eq => EQ,
        PrimOp::Ne => LT | GT,
        _ => return None,
    })
}

/// Whether `t` is an integer type, and whether it is signed.
fn integer(t: Ty) -> Option<bool> {
    let p = Prim::ALL.get(t.0 as usize)?;
    p.is_integer().then(|| !p.is_unsigned())
}

/// A pair of keys and the orderings under which a comparison or a check
/// of it holds.
#[derive(Clone, Copy)]
struct Pair {
    node: u32,
    since: Since,
    mask: u64,
}

/// One part of a check: the pair, and the element step it clears
/// (`NONE`: the instruction's own check, which holds when all its parts
/// do).
#[derive(Clone, Copy)]
struct Need {
    step: u32,
    pair: Pair,
}

#[derive(Default)]
pub(super) struct State {
    compares: HashMap<u32, Pair>,
    /// Per checked instruction, its needs' range in `needs`.
    checks: HashMap<u32, (usize, usize)>,
    needs: Vec<Need>,
    /// Per `and` or `or`: the last preorder number its right operand's
    /// facts hold through, the end of its chain.
    ends: HashMap<u32, u32>,
    /// Per `and` or `or` whose left operand is the one just before it in
    /// its chain: that one.
    chained: HashMap<u32, u32>,
    folded: Vec<(u32, bool)>,
    cleared: Vec<(u32, u32)>,
}

/// Whether `b` has an integer comparison, the only source of a fact.
pub(super) fn candidates(b: &Body) -> bool {
    (0..b.len())
        .any(|i| b.tags[i] == Tag::Prim && PrimOp::from_u32(b.data[i][0]).and_then(holds).is_some())
}

impl State {
    /// Writes the folds and cleared checks into `b`. Whether it changed.
    pub(super) fn apply(self, b: &mut Body) -> bool {
        for &(i, value) in &self.folded {
            let at = u32_of(b.consts.len());
            b.consts.push((Ty::BOOL, u64::from(value)));
            let coercion = u32_of(b.extra.len());
            b.extra
                .extend_from_slice(&[2, Coercion::Identity as u32, NONE]);
            b.tags[i as usize] = Tag::Coerce;
            b.data[i as usize] = [Ref::konst(at).0, coercion];
        }
        for &(i, step) in &self.cleared {
            let i = i as usize;
            match b.tags[i] {
                Tag::Intrinsic => b.data[i][0] |= IntrinsicOp::IN_RANGE,
                Tag::Call => b.clear_call_check(i),
                _ => b.uncheck_elem(i, step as usize),
            }
        }
        !self.folded.is_empty() || !self.cleared.is_empty()
    }
}

impl Walk<'_> {
    /// The key of operand `w`: a constant's own node, read at no row
    /// (`NONE`), or [`Self::value_key`]'s. A local stored once with a copy
    /// of another local stands for its own place: `i := j` then `j += 1`
    /// leaves `i` as it was, which the place `j` is not. One stored with a
    /// length or a sum stands for that value, as both sites of
    /// `size := bytes_len(text)` and `bytes_at(text, i)` need.
    fn operand_key(
        &mut self,
        w: u32,
        exposed: &[bool],
        single: &[(u32, u32)],
    ) -> Option<(u32, u32)> {
        let Some(v) = Ref(w).as_inst() else {
            let &(ty, bits) = self.b.consts.get((w & !Ref::CONST_BIT) as usize)?;
            return Some((self.keys.konst(ty, bits), NONE));
        };
        if let Some(l) = self.b.local_read(v.0 as usize)
            && let Some(&(store, value)) = single.get(l.idx())
            && store != NONE
            && Ref(value)
                .as_inst()
                .is_some_and(|x| self.b.local_read(x.0 as usize).is_some())
        {
            return Some((self.keys.root(true, l.raw(), exposed), w));
        }
        self.value_key(w, exposed, single)
    }

    /// The pair of keys `a` and `c` in one domain, and `mask` for `(a, c)`
    /// as the pair's node orders them. Two constants are the folder's.
    fn pair(&mut self, a: (u32, u32), c: (u32, u32), mask: u64, signed: bool) -> Option<Pair> {
        if a.1 == NONE && c.1 == NONE {
            return None;
        }
        let (lo, hi, mask) = if a.0 <= c.0 {
            (a, c, mask)
        } else {
            (c, a, mirror(mask))
        };
        // Each generation rests on the earliest read of an operand that
        // depends on it: a constant, a value or a fixed local depends on
        // none, a length behind a reference on memory alone.
        let nodes = &self.keys.nodes;
        let entry = &self.tree.entry;
        let earliest = |depends: fn(&super::Node) -> bool| {
            [lo, hi]
                .into_iter()
                .filter(|k| k.1 != NONE && depends(&nodes[k.0 as usize]))
                .map(|k| k.1)
                .min_by_key(|&r| entry[r as usize])
                .unwrap_or(NONE)
        };
        let since = Since {
            loc: earliest(|n| n.loc),
            mem: earliest(|n| n.mem),
        };
        let node = self.keys.child(lo.0, Step::Cmp(hi.0, signed));
        Some(Pair { node, since, mask })
    }

    /// The instruction whose value instruction `i`, when it is a length,
    /// is the length of: `ListLen`'s operand, a [`Check::Len`] call's
    /// argument.
    pub(super) fn length_of(&self, i: usize) -> Option<u32> {
        let b = self.b;
        let of = match b.tags[i] {
            Tag::Intrinsic if IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::ListLen) => {
                *b.record(b.data[i][1]).first()?
            }
            Tag::Call
                if b.callee(i)
                    .is_some_and(|c| self.access.and_then(|a| a(&c)) == Some(Check::Len)) =>
            {
                *b.call_args(i).first()?
            }
            _ => return None,
        };
        Ref(of).as_inst().map(|v| v.0)
    }

    /// The key of the length of collection value `v`.
    fn len_key(&mut self, v: u32, exposed: &[bool], single: &[(u32, u32)]) -> Option<(u32, u32)> {
        Ref(v).as_inst()?;
        let (node, since) = self.place_key(
            PlaceRoot::Value(Ref(v)),
            Vec::new(),
            v,
            exposed,
            single,
            false,
        )?;
        Some((self.keys.child(node, Step::Len), since))
    }

    /// The keys of every comparison and check, and the chains of
    /// short-circuit operators. One pass over the instructions.
    pub(super) fn census(&mut self, exposed: &[bool], single: &[(u32, u32)]) {
        let b = self.b;
        let Some(access) = self.access else {
            return;
        };
        let mut cmp = std::mem::take(&mut self.cmp);
        for i in 0..b.len() {
            charge(1);
            if self.tree.entry[i] == NONE {
                continue;
            }
            let row = u32_of(i);
            let [a, w] = b.data[i];
            // A compared operand, a chain link or a checked access each
            // finish here; a place read, stored or lent goes on below.
            let place = match b.tags[i] {
                Tag::Prim => {
                    let (Some(mask), &[x, y]) = (PrimOp::from_u32(a).and_then(holds), b.record(w))
                    else {
                        continue;
                    };
                    let Some(ty) = b.value_ty(x).filter(|&t| b.value_ty(y) == Some(t)) else {
                        continue;
                    };
                    let Some(signed) = integer(ty) else {
                        continue;
                    };
                    if let (Some(kx), Some(ky)) = (
                        self.operand_key(x, exposed, single),
                        self.operand_key(y, exposed, single),
                    ) && let Some(p) = self.pair(kx, ky, mask, signed)
                    {
                        cmp.compares.insert(row, p);
                    }
                    continue;
                }
                Tag::And | Tag::Or => {
                    // The chain's previous operator: the left operand, of
                    // the same kind, just before this one in preorder.
                    if let Some(l) = Ref(a).as_inst()
                        && b.tags[l.0 as usize] == b.tags[i]
                        && self.tree.entry[l.0 as usize] != NONE
                        && self.tree.exit[l.0 as usize] + 1 == self.tree.entry[i]
                    {
                        cmp.chained.insert(row, l.0);
                    }
                    continue;
                }
                Tag::Intrinsic if a == IntrinsicOp::StrIndex as u32 => {
                    if let &[text, index] = b.record(w) {
                        let lo = cmp.needs.len();
                        self.need_at(&mut cmp, NONE, text, index, exposed, single);
                        let hi = cmp.needs.len();
                        if hi == lo + 1 {
                            cmp.checks.insert(row, (lo, hi));
                        } else {
                            cmp.needs.truncate(lo);
                        }
                    }
                    continue;
                }
                Tag::Call => {
                    let Some(check) = b.callee(i).and_then(|c| access(&c)) else {
                        continue;
                    };
                    if b.call_check_cleared(i)
                        || !matches!(b.call_providers(i), hd_tir::ir::Providers::None)
                    {
                        continue;
                    }
                    let lo = cmp.needs.len();
                    let want = match (check, b.call_args(i)) {
                        (Check::At, &[text, index]) => {
                            self.need_at(&mut cmp, NONE, text, index, exposed, single);
                            Some(1)
                        }
                        (Check::Slice, &[text, start, end]) => {
                            let ks = self.operand_key(start, exposed, single);
                            let ke = self.operand_key(end, exposed, single);
                            if let (Some(ks), Some(ke)) = (ks, ke) {
                                // Two constants in order need nothing.
                                let both = ks.1 == NONE && ke.1 == NONE;
                                let ordered = both && self.const_le(start, end);
                                if !ordered && let Some(p) = self.pair(ks, ke, LT | EQ, false) {
                                    cmp.needs.push(Need {
                                        step: NONE,
                                        pair: p,
                                    });
                                }
                                if let Some(len) = Ref(text)
                                    .as_inst()
                                    .and_then(|_| self.len_key(text, exposed, single))
                                    && let Some(p) = self.pair(ke, len, LT | EQ, false)
                                {
                                    cmp.needs.push(Need {
                                        step: NONE,
                                        pair: p,
                                    });
                                }
                                Some(if ordered { 1 } else { 2 })
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    let hi = cmp.needs.len();
                    if want.is_some_and(|w| hi == lo + w) {
                        cmp.checks.insert(row, (lo, hi));
                    } else {
                        cmp.needs.truncate(lo);
                    }
                    continue;
                }
                Tag::Read | Tag::Store | Tag::Ref => b.decode_place(a),
                _ => continue,
            };
            let Some(p) = place else {
                continue;
            };
            if !p.proj.iter().any(|s| matches!(s, Proj::Elem(_))) {
                continue;
            }
            if b.tags[i] == Tag::Read && w == ReadMode::Move as u32 {
                continue;
            }
            let lo = cmp.needs.len();
            self.need_elems(&mut cmp, row, &p, exposed, single);
            if cmp.needs.len() > lo {
                cmp.checks.insert(row, (lo, cmp.needs.len()));
            }
        }
        // Each chain's end, from its last operator back.
        for &x in self.tree.order.iter().rev() {
            if matches!(b.tags[x as usize], Tag::And | Tag::Or) {
                let own = self.tree.exit[x as usize];
                let end = cmp.ends.get(&x).copied().unwrap_or(own).max(own);
                cmp.ends.insert(x, end);
                if let Some(&l) = cmp.chained.get(&x) {
                    cmp.ends.insert(l, end);
                }
            }
        }
        self.cmp = cmp;
    }

    /// Whether constants `a` and `c` are in order, `a <= c` unsigned.
    fn const_le(&self, a: u32, c: u32) -> bool {
        let get = |w: u32| {
            self.b
                .consts
                .get((w & !Ref::CONST_BIT) as usize)
                .map(|k| k.1)
        };
        matches!((get(a), get(c)), (Some(x), Some(y)) if x <= y)
    }

    /// Records the need `index < len(text)` of a check at element `step`.
    fn need_at(
        &mut self,
        cmp: &mut State,
        step: u32,
        text: u32,
        index: u32,
        exposed: &[bool],
        single: &[(u32, u32)],
    ) {
        let Some(ki) = self.operand_key(index, exposed, single) else {
            return;
        };
        let Some(len) = self.len_key(text, exposed, single) else {
            return;
        };
        if let Some(pair) = self.pair(ki, len, LT, false) {
            cmp.needs.push(Need { step, pair });
        }
    }

    /// Records, per element step of place `p` that instruction `row`
    /// names, the need `index < len` of the list the steps before it reach.
    fn need_elems(
        &mut self,
        cmp: &mut State,
        row: u32,
        p: &Place,
        exposed: &[bool],
        single: &[(u32, u32)],
    ) {
        // The root's key once, then one step per projection: the list
        // before each element step is the node built so far.
        let Some((mut list, mut since)) =
            self.place_key(p.root, Vec::new(), row, exposed, single, false)
        else {
            return;
        };
        for (k, &s) in p.proj.iter().enumerate() {
            charge(1);
            if let Proj::Elem(ix) = s
                && let Some(ki) = self.operand_key(ix.0, exposed, single)
            {
                let len = (self.keys.child(list, Step::Len), since);
                if let Some(pair) = self.pair(ki, len, LT, false) {
                    cmp.needs.push(Need {
                        step: u32_of(k),
                        pair,
                    });
                }
            }
            let Some((step, read)) = self.step(s, exposed) else {
                return;
            };
            if read != NONE && self.tree.entry[read as usize] < self.tree.entry[since as usize] {
                since = read;
            }
            list = self.keys.child(list, step);
        }
    }

    /// The orderings the fact on `pair` allows at preorder number `p`,
    /// where its operands' reads are still current.
    fn orderings(&mut self, pair: Pair, p: u32) -> Option<u64> {
        if !self.current(pair.node, pair.since) {
            return None;
        }
        Some(match self.lookup(pair.node, p)? {
            Set::In(m) => m & ALL,
            Set::Out(m) => ALL & !m,
        })
    }

    /// At instruction `x`, preorder number `p`: folds the comparison a
    /// fact decides, and clears each check whose needs facts satisfy.
    pub(super) fn decide(&mut self, x: u32, p: u32) {
        if let Some(&pair) = self.cmp.compares.get(&x)
            && let Some(m) = self.orderings(pair, p)
            && m != 0
        {
            if m & !pair.mask == 0 {
                self.cmp.folded.push((x, true));
            } else if m & pair.mask == 0 {
                self.cmp.folded.push((x, false));
            }
        }
        let Some(&(lo, hi)) = self.cmp.checks.get(&x) else {
            return;
        };
        let mut k = lo;
        while k < hi {
            let step = self.cmp.needs[k].step;
            let mut all = true;
            while k < hi && self.cmp.needs[k].step == step {
                charge(1);
                let need = self.cmp.needs[k];
                all &= self
                    .orderings(need.pair, p)
                    .is_some_and(|m| m != 0 && m & !need.pair.mask == 0);
                k += 1;
            }
            if all {
                self.cmp.cleared.push((x, step));
            }
        }
    }

    /// The facts comparison `i` gives where it is `t`.
    pub(super) fn compare_truth(&mut self, i: usize, t: bool) {
        if let Some(&pair) = self.cmp.compares.get(&u32_of(i)) {
            let m = if t { pair.mask } else { ALL & !pair.mask };
            self.truths.push((pair.node, pair.since, Set::In(m)));
        }
    }

    /// The facts the right-hand block of short-circuit operator `x` runs
    /// under: its left operand's, or, in a chain, only the previous
    /// operator's right operand's, the rest being in scope already.
    pub(super) fn short_circuit_truth(&mut self, x: u32) {
        let b = self.b;
        let i = x as usize;
        let t = b.tags[i] == Tag::And;
        let from = match self.cmp.chained.get(&x) {
            Some(&l) => b.data[l as usize][1],
            None => b.data[i][0],
        };
        self.truth_in(from, t, 1);
    }

    /// The last preorder number the facts of operator `x`'s right-hand
    /// block hold through.
    pub(super) fn chain_end(&self, x: u32) -> u32 {
        self.cmp
            .ends
            .get(&x)
            .copied()
            .unwrap_or(self.tree.exit[x as usize])
    }
}

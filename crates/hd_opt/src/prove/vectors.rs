//! Bounds checks of `std.simd` accesses that a loop's test proves (#875).
//! rustc's LLVM drops a slice check under `while at + 16 <= len` once
//! `IndVarSimplify` marks `at + 16` as not wrapping and `GVN` meets the same
//! compare under the dominating branch, and keeps it under
//! `while len - at >= 16` from a start it cannot bound, where `len - at`
//! may wrap (`-C opt-level=3`, read in the IR). These proofs take that
//! line, as `ConstraintElimination`'s facts from dominating conditions do:
//! - a lane read, write or test at the loop's induction from 0 below a
//!   constant no larger than the vector's lane count
//!   ([`super::Lists::induction`]);
//! - a `load_str` at a local `at` whose loop test is
//!   `len - at >= C`, `C` at least the load's width, `len` the same
//!   string's byte length, read in the loop's own statements before any
//!   change of `at` there, where `at <= len` holds on every path: every
//!   store of `at` is a start known not past `len` (0, or a value a
//!   dominating test that returns sent away when past it), or `at + k`
//!   under such a loop test with `C >= k`, read before any other change of
//!   `at` in that loop ([`super::Lists::rises_within`]). Then `len - at`
//!   does not wrap, so the test gives `at + C <= len`.
//!
//! Cost: per loop, one pass over its own instructions; per `load_str`,
//! one pass over its offset local's stores, each with its enclosing
//! loops' tests or, for a start, its enclosing blocks' earlier statements.

use hd_tir::ir::{NONE, PrimOp, Ref, Tag, VecOp, local_flags};

use super::{Lists, read_local, usize_ty};

impl Lists<'_> {
    /// The `Vector` accesses of loop `l`, whose canonical `test` leaves
    /// the loop in its second arm, that the test proves in range.
    pub(super) fn vector_proofs(&self, l: u32, test: u32) -> Vec<u32> {
        let b = self.b;
        let own = self.nest.own(l);
        super::scans(own.len());
        let mut ind = None;
        let mut out = Vec::new();
        for &x in own {
            if b.tags[x as usize] != Tag::Vector {
                continue;
            }
            let args = b.record(b.data[x as usize][1]);
            let proven = match VecOp::from_u32(b.data[x as usize][0]) {
                Some(VecOp::Lane | VecOp::WithLane | VecOp::Test) => {
                    let ind = ind.get_or_insert_with(|| self.induction(l, test));
                    match (ind.as_ref(), args) {
                        (Some(ind), [v, k, ..]) => {
                            self.const_usize(ind.len).is_some_and(|n| {
                                self.cx
                                    .vector_lanes(self.ty_of(*v))
                                    .is_some_and(|lanes| n <= u64::from(lanes))
                            }) && self.induction_index(ind, *k, x)
                        }
                        _ => false,
                    }
                }
                Some(VecOp::LoadStr) => match args {
                    [s, r] => self.guarded_load(l, test, x, *s, *r),
                    _ => false,
                },
                _ => false,
            };
            if proven {
                out.push(x);
            }
        }
        out
    }

    /// Whether `load_str(s, r)`, instruction `x` in loop `l` with `test`,
    /// reads within the string.
    fn guarded_load(&self, l: u32, test: u32, x: u32, s: u32, r: u32) -> bool {
        let b = self.b;
        let Some((at, string, c)) = self.offset_guard(test) else {
            return false;
        };
        let width = self.cx.vector_lanes(b.ty[x as usize]);
        width.is_some_and(|w| u64::from(w) <= c)
            && read_local(b, r) == Some(at)
            && self.text_local(s) == Some(string)
            && self.unchanged_since_test(l, test, at, r)
            && self.rises_within(at, string)
    }

    /// The local `at`, the string local and `C` of a loop test whose
    /// condition (or the first operand of its `&&`) is `len - at >= C`.
    fn offset_guard(&self, test: u32) -> Option<(usize, usize, u64)> {
        let b = self.b;
        let mut cond = b.data[test as usize][0];
        while Ref(cond).as_inst().is_some() && b.tags[cond as usize] == Tag::And {
            cond = b.data[cond as usize][0];
        }
        if !self.is_op(cond, Tag::Prim, PrimOp::Ge as u32) {
            return None;
        }
        let [sub, c] = *b.record(b.data[cond as usize][1]) else {
            return None;
        };
        if !self.is_op(sub, Tag::Prim, PrimOp::Sub as u32) {
            return None;
        }
        let [len, at] = *b.record(b.data[sub as usize][1]) else {
            return None;
        };
        let at = read_local(b, at)
            .filter(|&a| self.plain_index_local(a) && b.local_ty[a] == usize_ty())?;
        Some((at, self.length_of(len)?, self.const_usize(c)?))
    }

    /// The string local whose byte length `len` is: `bytes_len(s)` of an
    /// unchanged string local, through single stores and inlined results.
    fn length_of(&self, len: u32) -> Option<usize> {
        let call = self.source(len);
        if Ref(call).as_inst().is_none() || self.intrinsic(call).as_deref() != Some("bytes_len") {
            return None;
        }
        self.text_local(*self.b.call_args(call as usize).first()?)
    }

    /// The string local value `s` reads, when no store changes it.
    fn text_local(&self, s: u32) -> Option<usize> {
        let b = self.b;
        read_local(b, self.source(s)).filter(|&t| {
            self.sets.stores[t].is_empty()
                && !(self.cell)(t)
                && b.local_flags[t] & (local_flags::CAPTURED | local_flags::CAPTURED_ASSIGNED) == 0
        })
    }

    /// Whether read `r` of `at`, in loop `l`'s own statements after its
    /// `test`, sees the value the test read: every store of `at` in the
    /// loop comes after `r`.
    fn unchanged_since_test(&self, l: u32, test: u32, at: usize, r: u32) -> bool {
        self.topo.loop_of[r as usize] == l
            && self.after_test(test, r)
            && self.sets.stores[at]
                .iter()
                .filter(|&&(st, _)| self.in_loop(st, l))
                .all(|&(st, _)| self.dominates(r, st))
    }

    /// Whether `at <= bytes_len(text)` wherever `at` is read: each store
    /// of `at` keeps it (module docs).
    fn rises_within(&self, at: usize, text: usize) -> bool {
        let b = self.b;
        self.sets.stores[at].iter().all(|&(st, value)| {
            if value == NONE {
                return false;
            }
            // `at + k` under a test of an enclosing loop.
            let mut l = self.topo.loop_of[st as usize];
            while l != NONE {
                if self.guarded_step(l, at, text, value) {
                    return true;
                }
                let up = self.topo.loop_of[l as usize];
                l = if up == l { NONE } else { up };
            }
            // A start: 0, or a local a dominating test bounds, perhaps
            // through a tuple a `let` destructures.
            let start = self.source(self.tuple_part(self.source(value)));
            self.const_usize(start) == Some(0)
                || read_local(b, start).is_some_and(|from| self.bounded_start(st, from, text))
        })
    }

    /// Element `k` of a tuple literal that read `v` reads as `.k`, else `v`.
    fn tuple_part(&self, v: u32) -> u32 {
        let b = self.b;
        let Some(i) = Ref(v).as_inst() else {
            return v;
        };
        if let Some((base, hd_tir::ir::Step::Field(k))) = b.read_step(i.0 as usize)
            && let base = self.source(base)
            && Ref(base).as_inst().is_some()
            && b.tags[base as usize] == Tag::NewTuple
            && b.data[base as usize][0] == NONE
            && let Some(&part) = b.record(b.data[base as usize][1]).get(k as usize)
        {
            return part;
        }
        v
    }

    /// Whether `value`, stored to `at` in loop `l`, is `at + k` read in
    /// the loop's own statements after a test `len - at >= C` with `k <= C`.
    fn guarded_step(&self, l: u32, at: usize, text: usize, value: u32) -> bool {
        let b = self.b;
        let Some((guard, false)) = self.loop_guard(l) else {
            return false;
        };
        let Some((guarded, of, c)) = self.offset_guard(guard) else {
            return false;
        };
        if guarded != at || of != text || !self.is_op(value, Tag::Prim, PrimOp::Add as u32) {
            return false;
        }
        let [ra, k] = *b.record(b.data[value as usize][1]) else {
            return false;
        };
        read_local(b, ra) == Some(at)
            && self.const_usize(k).is_some_and(|k| k <= c)
            && self.unchanged_since_test(l, guard, at, ra)
    }

    /// Whether store `st` of local `from`'s value follows, in a block
    /// around it, a test `from >= len` (or `from > len`) whose first arm
    /// never finishes, `from` never stored.
    fn bounded_start(&self, st: u32, from: usize, text: usize) -> bool {
        let b = self.b;
        if !self.sets.stores[from].is_empty() || !self.plain_index_local(from) {
            return false;
        }
        let guard = |g: u32| {
            let [cond, arms] = b.data[g as usize];
            b.tags[g as usize] == Tag::If
                && (self.is_op(cond, Tag::Prim, PrimOp::Ge as u32)
                    || self.is_op(cond, Tag::Prim, PrimOp::Gt as u32))
                && b.record(arms)
                    .first()
                    .is_some_and(|&arm| arm != NONE && b.ty[arm as usize] == hd_types::Ty::NEVER)
                && matches!(*b.record(b.data[cond as usize][1]), [f, len]
                    if read_local(b, f) == Some(from) && self.length_of(len) == Some(text))
        };
        let mut cur = st;
        loop {
            let blk = self.topo.blk[cur as usize];
            if blk == NONE {
                return false;
            }
            let before = &b.record(b.data[blk as usize][0])[..self.topo.pos[cur as usize] as usize];
            super::scans(before.len());
            if before.iter().any(|&g| guard(g)) {
                return true;
            }
            cur = blk;
        }
    }
}

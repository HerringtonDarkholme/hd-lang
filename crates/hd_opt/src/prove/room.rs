//! In release, the pushes a counted loop makes after a reservation of at
//! least its round count: each has room, so it carries
//! [`IntrinsicOp::ROOM`] and the backend writes no capacity test. A
//! comprehension over `0..n` or over a list reserves its count once
//! before its loop, as `List.map` reserves `self.len()`; LLVM can drop
//! the test the same way only after inlining `Vec::push` and proving
//! `len < cap` from `with_capacity`, which hd states here once.
//!
//! A reservation `r` of `c` more elements, `ListReserve(acc, c)` or a
//! call of std's `list_room(&mut acc, c, most)` (whatever `most`, since
//! its capacity is never below `len + c`), leaves room for `c` pushes
//! onto local list `acc`. Only a push, a store of all of `acc`, a move or
//! drop of it, a change through a reference, or a copy of a shared
//! buffer uses that room up, so push `p` in loop `l` has room when:
//! - `r` is a statement of `l`'s block before it, and between them and
//!   in `l` nothing that names `acc` but `p` uses the room up
//!   ([`Lists::keeps_room`]): each `IsUnique` of it is `fresh`, a buffer
//!   nothing else holds;
//! - every `Ref` of `acc` whose loan may reach `l` ended before it, after
//!   `r` only among the loan ends right after it ([`Lists::loan_ended`]);
//!   no closure captures `acc`;
//! - `l` is a counted loop ([`Lists::counted`]): an integer local `i`
//!   set to `a` before it, stepped by `i + 1` once every round that its
//!   test `i < e` let through, leaving only by that test, so at most
//!   `max(e - a, 0)` rounds run `p`, which runs once a round at most;
//! - `c` is at least that ([`Lists::covers`]): equal to `e` from `a = 0`,
//!   both constants, two lengths of one list nothing changes, or the
//!   comprehension's own count `if a < e: e - a else: 0` computed in
//!   `i64`, where `a` and `e` are read before the loop.
//!
//! A store of all of `acc` that moves another list in passes on the room
//! that list has where it moves, as `with_capacity` returns its reserved
//! list ([`Lists::reserved`]).
//!
//! Cost: a table of each local's uses in preorder, once per body; per
//! loop with a push, one walk of its test; per push, one walk of its
//! list's uses from the loop back to the reservation and on to the
//! store or push before it.

use hd_tir::ir::{IntrinsicOp, NONE, PlaceRoot, PrimOp, Proj, ReadMode, Ref, Tag, unique_word};
use hd_types::{Prim, Ty};

use super::{ListRoot, Lists, init_and_step, read_local, scans};

/// A counted loop's induction ([`Lists::counted`]).
struct Counted {
    /// The loop's test, an `If`.
    test: u32,
    /// The induction local.
    current: usize,
    /// Its store before the loop and that store's value.
    init: (u32, u32),
    /// The bound the test compares it with, read on each round.
    end: u32,
}

/// The place root of local `x`.
fn local(x: usize) -> PlaceRoot {
    PlaceRoot::Local(hd_base::LocalId::from_raw(hd_tir::ir::u32_of(x)))
}

/// The integer type `ty` is.
fn int_prim(ty: Ty) -> Option<Prim> {
    Prim::ALL
        .into_iter()
        .find(|&p| p.is_integer() && Ty::prim(p) == ty)
}

/// Whether `e - a` of integer type `ty` is exact in `i64`, as the
/// comprehension counts: 32 bits at most, `usize` too on Wasm32
/// (`types.usize.width`), the one target. A 64-bit type's difference may
/// wrap in release, so its count may be short.
fn counts_exactly(ty: Ty) -> bool {
    int_prim(ty).is_some_and(|p| !matches!(p, Prim::I64 | Prim::U64))
}

impl Lists<'_> {
    /// Loop `l`'s pushes that have room ([`self`]).
    pub(super) fn room(&self, l: u32) -> Vec<usize> {
        let own = self.nest.own(l);
        scans(own.len());
        let pushes: Vec<u32> = own
            .iter()
            .copied()
            .filter(|&p| self.pushed_list(p).is_some())
            .collect();
        if pushes.is_empty() {
            return Vec::new();
        }
        let Some(counted) = self.counted(l) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in pushes {
            let Some(root) = self.pushed_list(p).filter(|r| r.path.is_empty()) else {
                continue;
            };
            if self.after_test(counted.test, p)
                && let Some(c) = self.reserved(root.local as usize, l, p)
                && self.covers(c, l, &counted)
            {
                out.push(p as usize);
            }
        }
        out
    }

    /// Loop `l`'s induction when it is counted ([`self`]).
    fn counted(&self, l: u32) -> Option<Counted> {
        let b = self.b;
        let (test, first) = self.loop_guard(l)?;
        if first {
            return None;
        }
        let mut lt = b.data[test as usize][0];
        while Ref(lt).as_inst().is_some() && b.tags[lt as usize] == Tag::And {
            lt = b.data[lt as usize][0];
        }
        if !self.is_op(lt, Tag::Prim, PrimOp::Lt as u32) {
            return None;
        }
        let [cur, end] = *b.record(b.data[lt as usize][1]) else {
            return None;
        };
        let current = read_local(b, cur)?;
        let ty = self.ty_of(cur);
        int_prim(ty)?;
        if self.ty_of(end) != ty || !self.plain_index_local(current) {
            return None;
        }
        let [init, step] = init_and_step(&self.sets.stores[current], |x| self.in_loop(x, l))?;
        if self.in_loop(init.0, l)
            || !self.dominates(init.0, l)
            || self.topo.loop_of[step.0 as usize] != l
            || !self.is_op(step.1, Tag::Prim, PrimOp::Add as u32)
        {
            return None;
        }
        let [before, one] = *b.record(b.data[step.1 as usize][1]) else {
            return None;
        };
        let one = Ref(one).as_inst().is_none()
            && one != NONE
            && b.consts[(one & !Ref::CONST_BIT) as usize] == (ty, 1);
        if read_local(b, before) != Some(current) || !one {
            return None;
        }
        // The step runs on every round the test lets through.
        let body = b.data[l as usize][0];
        let go_on = b.record(b.data[test as usize][1]).first().copied();
        let blk = self.topo.blk[step.0 as usize];
        if !(blk == body && self.dominates(test, step.0) || Some(blk) == go_on) {
            return None;
        }
        // The bound holds one value through the loop.
        if let Some(x) = read_local(b, end) {
            let fixed = match self.sets.stores[x][..] {
                [] => true,
                [(set, _)] => self.dominates(set, l),
                _ => false,
            };
            if !fixed || !self.plain_index_local(x) {
                return None;
            }
        } else {
            let v = self.source(end);
            if Ref(v).as_inst().is_some() && !self.computed_before(v, l) {
                return None;
            }
        }
        (self.exits(l) == 1).then_some(Counted {
            test,
            current,
            init,
            end,
        })
    }

    /// The branches in loop `l` that leave it or go round again early.
    pub(super) fn exits(&self, l: u32) -> usize {
        let b = self.b;
        let members = self.nest.loop_body(l);
        scans(members.len());
        members
            .iter()
            .filter(|&&i| matches!(b.tags[i as usize], Tag::Break | Tag::Continue))
            .filter(|&&i| !self.in_loop(b.label_inst[b.data[i as usize][0] as usize], l))
            .count()
    }

    /// The count of the reservation local list `acc` has room under at
    /// `t`, loop `l` with push `p` or a move out of `acc`, from `acc`'s
    /// uses in preorder ([`self`]): those in `t` keep the room; back from
    /// it, those up to the nearest reservation, a statement of `t`'s
    /// block, keep it too; and back from there to a store of all of
    /// `acc` or a push onto it before `t`, every `Ref` whose loan may
    /// reach `t` ended in time ([`Lists::loan_ended`]). A store of all of
    /// `acc` that moves another list in is a reservation of what that
    /// list has room for where it moves, as `with_capacity` returns its
    /// reserved list.
    fn reserved(&self, acc: usize, t: u32, p: u32) -> Option<u32> {
        let (b, topo, nest) = (self.b, self.topo, self.nest);
        // The body's captures as they stand: a closure the checker made and
        // inlining removed leaves its `CAPTURED` flags behind.
        if b.cap_local.iter().any(|c| c.idx() == acc) {
            return None;
        }
        let blk = topo.blk[t as usize];
        let at = topo.pos[t as usize] as usize;
        let uses = self.uses_of(acc);
        let lo = uses.partition_point(|&u| nest.entry(u) < nest.entry(t));
        let hi = uses.partition_point(|&u| nest.entry(u) <= nest.exit(t));
        scans(hi - lo);
        if !uses[lo..hi]
            .iter()
            .all(|&u| u == t || self.keeps_room(acc, u, p))
        {
            return None;
        }
        // The statement of `blk` that holds `u`, when one does.
        let holder = |u: u32| {
            if topo.blk[u as usize] == blk {
                Some(u)
            } else {
                nest.child_above(blk, u)
            }
        };
        let mut found: Option<(usize, u32)> = None;
        let mut ends = Vec::new();
        for &u in uses[..lo].iter().rev() {
            scans(1);
            if b.tags[u as usize] == Tag::LoanEnd {
                ends.push(u);
                continue;
            }
            let whole = b.tags[u as usize] == Tag::Store
                && b.decode_place(b.data[u as usize][0])
                    .is_some_and(|q| q.proj.is_empty());
            let Some((r, _)) = found else {
                let s = holder(u)?;
                let k = topo.pos[s as usize] as usize;
                if let Some(c) = self.reservation(acc, blk, k) {
                    found = Some((k, c));
                } else if whole && s == u {
                    let (y, moved) = self.moved_list(b.data[u as usize][1])?;
                    found = Some((k, self.reserved(y, moved, NONE)?));
                } else if !self.keeps_room(acc, u, NONE) {
                    return None;
                }
                continue;
            };
            // Before the reservation: a loan of `acc` that may reach `t`
            // must have ended.
            let barrier = (whole || self.pushed_list(u).is_some()) && self.dominates(u, t);
            if barrier {
                break;
            }
            if b.tags[u as usize] == Tag::Ref && !self.loan_ended(u, &ends, blk, r, at, t) {
                return None;
            }
        }
        found.map(|(_, c)| c)
    }

    /// The list local value `v` moves out of and the move, through
    /// identity coercions and inlined calls' scopes.
    fn moved_list(&self, mut v: u32) -> Option<(usize, u32)> {
        let b = self.b;
        for _ in 0..b.len() {
            let i = Ref(v).as_inst()?.0 as usize;
            match b.tags[i] {
                Tag::Coerce
                    if b.record(b.data[i][1]).first()
                        == Some(&(hd_tir::ir::Coercion::Identity as u32)) =>
                {
                    v = b.data[i][0];
                }
                Tag::Scope if self.sets.breaks.get(b.data[i][0] as usize) == Some(&1) => {
                    v = b.wrapper_value(i)?;
                }
                Tag::Read if b.data[i][1] == ReadMode::Move as u32 => {
                    let place = b.decode_place(b.data[i][0])?;
                    let PlaceRoot::Local(y) = place.root else {
                        return None;
                    };
                    return place.proj.is_empty().then_some((y.idx(), v));
                }
                _ => return None,
            }
        }
        None
    }

    /// Whether the loan of `Ref` `x`, before the reservation in statement
    /// `r` of block `blk`, ends before `t`, statement `at` of it: a loan
    /// is a guard of its block, so one in a block that does not hold `t`
    /// ended with it; any other needs a `LoanEnd` among `ends` that runs
    /// before `t`, before the reservation or among the loan ends right
    /// after it.
    fn loan_ended(&self, x: u32, ends: &[u32], blk: u32, r: usize, at: usize, t: u32) -> bool {
        let (b, topo) = (self.b, self.topo);
        if !self.dominates(x, t) {
            return true;
        }
        let stmts = b.record(b.data[blk as usize][0]);
        let run = stmts[r + 1..at]
            .iter()
            .take_while(|&&s| b.tags[s as usize] == Tag::LoanEnd)
            .count();
        ends.iter().any(|&e| {
            let of_x = b
                .decode_place(b.data[e as usize][0])
                .is_some_and(|q| q.root == PlaceRoot::Value(Ref(x)) && q.proj.is_empty());
            let in_time = if topo.blk[e as usize] == blk {
                (topo.pos[e as usize] as usize) <= r + run
            } else {
                self.dominates(e, t)
            };
            of_x && in_time
        })
    }

    /// The count statement `k` of block `blk` reserves for local list
    /// `acc`: an `Intrinsic ListReserve` of it, or the call of std's
    /// `list_room` with a reference to it, alone or in an inlined
    /// `reserve` whose other instructions keep the room
    /// ([`Lists::keeps_room`]), call nothing, and do not branch around
    /// the call.
    fn reservation(&self, acc: usize, blk: u32, k: usize) -> Option<u32> {
        let b = self.b;
        let s = b.record(b.data[blk as usize][0])[k];
        let i = s as usize;
        if b.tags[i] == Tag::Intrinsic
            && IntrinsicOp::from_u32(b.data[i][0]) == Some(IntrinsicOp::ListReserve)
        {
            let [list, count] = *b.record(b.data[i][1]) else {
                return None;
            };
            let root = self.list_root(list)?;
            return (root.path.is_empty() && root.local as usize == acc).then_some(count);
        }
        let members = self.nest.statements(b, blk, k, k);
        scans(members.len());
        let calls = |x: &&u32| match b.tags[**x as usize] {
            Tag::Call
            | Tag::CallValue
            | Tag::DefaultCall
            | Tag::Await
            | Tag::AwaitValue
            | Tag::AwaitAll => true,
            Tag::Intrinsic => !matches!(
                IntrinsicOp::from_u32(b.data[**x as usize][0]),
                Some(IntrinsicOp::ListLen | IntrinsicOp::MapLen | IntrinsicOp::Item)
            ),
            _ => false,
        };
        let &[call] = &members.iter().filter(calls).copied().collect::<Vec<_>>()[..] else {
            return None;
        };
        if self.intrinsic(call).as_deref() != Some("list_room") {
            return None;
        }
        // In an inlined `reserve`, the call runs whenever the scope does:
        // a statement of its body, which nests nothing and leaves before
        // it by nothing.
        if call != s {
            let body = b.data[i][0];
            if b.tags[i] != Tag::Scope
                || !members
                    .iter()
                    .all(|&x| x == s || x == body || self.topo.blk[x as usize] == body)
            {
                return None;
            }
            let stmts = b.record(b.data[body as usize][0]);
            let before = &stmts[..self.topo.pos[call as usize] as usize];
            if before
                .iter()
                .any(|&x| matches!(b.tags[x as usize], Tag::Break | Tag::Continue | Tag::Return))
            {
                return None;
            }
        }
        let &[reference, count, _most] = b.call_args(call as usize) else {
            return None;
        };
        let source =
            hd_tir::own::promote::reference_source(b, Ref(reference).as_inst()?.0 as usize);
        let place = b.decode_place(b.data[source][0])?;
        let lent = b.tags[source] == Tag::Ref && place.root == local(acc) && place.proj.is_empty();
        let rest = members
            .iter()
            .all(|&x| x == call || x as usize == source || self.keeps_room(acc, x, NONE));
        (lent && rest).then_some(count)
    }

    /// Whether instruction `i` keeps the room in local list `acc`, push
    /// `p` aside: it reads the list's length or an item, stores an
    /// element, reads it without moving, makes a fresh buffer its own,
    /// or does not name it.
    fn keeps_room(&self, acc: usize, i: u32, p: u32) -> bool {
        let b = self.b;
        let x = i as usize;
        let tag = b.tags[x];
        if tag == Tag::Intrinsic {
            let op = IntrinsicOp::from_u32(b.data[x][0]);
            let on_acc = b.record(b.data[x][1]).first().is_some_and(|&list| {
                self.list_root(list)
                    .is_some_and(|r| r.local as usize == acc)
            });
            return i == p
                || !on_acc
                || matches!(op, Some(IntrinsicOp::ListLen | IntrinsicOp::Item));
        }
        if !matches!(
            tag,
            Tag::Read | Tag::Store | Tag::Ref | Tag::Drop | Tag::IsUnique
        ) {
            return true;
        }
        let Some(place) = b.decode_place(b.data[x][0]) else {
            return true;
        };
        if place.root != local(acc) {
            return true;
        }
        match tag {
            Tag::Read => b.data[x][1] != ReadMode::Move as u32,
            Tag::Store => matches!(place.proj.first(), Some(Proj::Elem(_))),
            Tag::IsUnique => b.data[x][1] == unique_word::FRESH,
            _ => false,
        }
    }

    /// Whether count `c` is at least the rounds of counted loop `l`
    /// ([`self`]).
    fn covers(&self, c: u32, l: u32, counted: &Counted) -> bool {
        let b = self.b;
        let start = self.source(counted.init.1);
        let end = self.source(counted.end);
        if let (Some(c), Some(a), Some(e)) = (
            self.const_int(self.source(c)),
            self.const_int(start),
            self.const_int(end),
        ) {
            return c >= e - a;
        }
        if self.const_int(start) == Some(0)
            && self.ty_of(counted.end) == super::usize_ty()
            && (self.same_value(l, c, counted.end) || self.same_length(c, counted.end))
        {
            return true;
        }
        // The comprehension's count: `if a < e: e - a else: 0` in `i64`.
        let v = self.source(c);
        if Ref(v).as_inst().is_none() || b.tags[v as usize] != Tag::If {
            return false;
        }
        let [then, other] = *b.record(b.data[v as usize][1]) else {
            return false;
        };
        let value =
            |arm: u32| (b.tags[arm as usize] == Tag::Block).then(|| b.data[arm as usize][1]);
        let (Some(then), Some(other)) = (value(then), value(other)) else {
            return false;
        };
        let wide = |r: u32| -> Option<u32> {
            (self.is_op(r, Tag::Prim, PrimOp::Conv as u32) && self.ty_of(r) == Ty::prim(Prim::I64))
                .then(|| b.record(b.data[r as usize][1]).first().copied())
                .flatten()
        };
        let cond = b.data[v as usize][0];
        if !self.is_op(cond, Tag::Prim, PrimOp::Lt as u32)
            || self.const_int(other) != Some(0)
            || !self.is_op(then, Tag::Prim, PrimOp::Conv as u32)
        {
            return false;
        }
        let [x, y] = *b.record(b.data[cond as usize][1]) else {
            return false;
        };
        let Some(&diff) = b.record(b.data[then as usize][1]).first() else {
            return false;
        };
        if !self.is_op(diff, Tag::Prim, PrimOp::Sub as u32)
            || *b.record(b.data[diff as usize][1]) != [y, x]
        {
            return false;
        }
        let (Some(a), Some(e)) = (wide(x), wide(y)) else {
            return false;
        };
        // `a` reads the induction where its start is all it has seen.
        let first = read_local(b, a) == Some(counted.current)
            && self.dominates(counted.init.0, a)
            && self.dominates(a, l);
        first
            && counts_exactly(self.ty_of(a))
            && self.ty_of(a) == self.ty_of(counted.end)
            && (self.same_value(l, e, counted.end) || self.same_read(e, counted.end, l))
    }

    /// The value of integer constant `r`, by its type's signedness.
    fn const_int(&self, r: u32) -> Option<i128> {
        if r == NONE || Ref(r).as_inst().is_some() {
            return None;
        }
        let (ty, bits) = self.b.consts[(r & !Ref::CONST_BIT) as usize];
        let prim = int_prim(ty)?;
        // `usize` is 32 bits on Wasm32 (`types.usize.width`).
        let width = match prim {
            Prim::I8 | Prim::U8 => 8,
            Prim::I16 | Prim::U16 => 16,
            Prim::I64 | Prim::U64 => 64,
            _ => 32,
        };
        let low = i128::from(bits) & ((1 << width) - 1);
        let negative = !prim.is_unsigned() && low >> (width - 1) == 1;
        Some(if negative { low - (1 << width) } else { low })
    }

    /// Whether `x` and `y` are one value through loop `l`
    /// ([`Lists::loop_value`]).
    fn same_value(&self, l: u32, x: u32, y: u32) -> bool {
        self.loop_value(l, x)
            .is_some_and(|v| self.loop_value(l, y) == Some(v))
    }

    /// Whether `x`, read before loop `l`, and `y`, the loop's bound, read
    /// one local set once before both.
    fn same_read(&self, x: u32, y: u32, l: u32) -> bool {
        let b = self.b;
        let (Some(u), Some(v)) = (read_local(b, x), read_local(b, y)) else {
            return false;
        };
        u == v
            && self.dominates(x, l)
            && matches!(self.sets.stores[u][..], [(set, _)] if self.dominates(set, x))
    }

    /// Whether `x` and `y` are lengths of one list nothing changes: a
    /// list a shared reference parameter refers to, reached through
    /// locals each set once to it, none pushed onto or lent.
    fn same_length(&self, x: u32, y: u32) -> bool {
        self.frozen_len(x)
            .is_some_and(|r| self.frozen_len(y).as_ref() == Some(&r))
    }

    fn frozen_len(&self, v: u32) -> Option<ListRoot> {
        let b = self.b;
        let n = self.source(v);
        if !self.is_op(n, Tag::Intrinsic, IntrinsicOp::ListLen as u32) {
            return None;
        }
        let mut root = self.list_root(*b.record(b.data[n as usize][1]).first()?)?;
        for _ in 0..b.local_ty.len() {
            let x = root.local as usize;
            if root.path.is_empty() {
                // A local copy of the list, which keeps its length.
                let &[(_, value)] = &self.sets.stores[x][..] else {
                    return None;
                };
                if !self.plain_index_local(x) || !self.pushes_of(x).is_empty() {
                    return None;
                }
                root = self.list_root(value)?;
                continue;
            }
            let shared = root.path == [Proj::Deref]
                && self.sets.stores[x].is_empty()
                && self.plain_index_local(x)
                && self.cx.shared_ref(b.local_ty[x]);
            return shared.then_some(root);
        }
        None
    }
}
